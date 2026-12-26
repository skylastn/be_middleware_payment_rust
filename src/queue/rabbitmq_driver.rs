//! A RabbitMQ queue driver speaking Laravel PHP's `laravel-queue-rabbitmq`
//! payload and exchange/queue layout, so PHP and Rust workers can share one
//! RabbitMQ broker.

use std::sync::Arc;
use std::time::Duration;

use lapin::options::{
    BasicGetOptions, BasicPublishOptions, ExchangeDeclareOptions, QueueBindOptions,
    QueueDeclareOptions, QueuePurgeOptions,
};
use lapin::types::{AMQPValue, FieldTable, LongString};
use lapin::{BasicProperties, Connection, ConnectionProperties, ExchangeKind};
use laravel::queue::{ConnectionDefinition, Driver, QueueSizes};
use serde_json::Value;
use tokio::sync::Mutex;

use crate::config::rabbitmq::RabbitMqSettings;
use crate::queue::php_rabbitmq_job::PhpRabbitMqJob;
use crate::queue::redis_driver::{attempt_count, split_payload, to_php_payload};

/// PHP-compatible RabbitMQ queue driver backed by `lapin`.
#[derive(Clone)]
pub struct RabbitMqDriver {
    settings: Arc<RabbitMqSettings>,
    connection: Arc<Mutex<Option<Connection>>>,
    connection_name: String,
}

impl RabbitMqDriver {
    pub fn new(settings: RabbitMqSettings) -> Self {
        Self {
            settings: Arc::new(settings),
            connection: Arc::new(Mutex::new(None)),
            connection_name: String::from("rabbitmq"),
        }
    }

    pub fn connection_name(mut self, name: &str) -> Self {
        self.connection_name = name.to_owned();
        self
    }

    pub fn settings(&self) -> &RabbitMqSettings {
        &self.settings
    }

    async fn channel(&self) -> laravel::Result<lapin::Channel> {
        let mut guard = self.connection.lock().await;
        let needs_connect = guard
            .as_ref()
            .is_none_or(|connection| !connection.status().connected());

        if needs_connect {
            let url = self.settings.amqp_url();
            let connection = Connection::connect(&url, ConnectionProperties::default())
                .await
                .map_err(|error| laravel::Error::msg(format!("RabbitMQ connect failed: {error}")))?;
            *guard = Some(connection);
        }

        let connection = guard
            .as_ref()
            .ok_or_else(|| laravel::Error::msg("RabbitMQ connection unavailable"))?;

        connection
            .create_channel()
            .await
            .map_err(|error| laravel::Error::msg(format!("RabbitMQ create_channel failed: {error}")))
    }

    fn exchange_kind(&self) -> ExchangeKind {
        match self.settings.exchange_type.to_ascii_lowercase().as_str() {
            "fanout" => ExchangeKind::Fanout,
            "topic" => ExchangeKind::Topic,
            "headers" => ExchangeKind::Headers,
            _ => ExchangeKind::Direct,
        }
    }

    async fn ensure_topology(&self, channel: &lapin::Channel, queue: &str) -> laravel::Result<()> {
        if !self.settings.exchange.is_empty() {
            channel
                .exchange_declare(
                    self.settings.exchange.as_str().into(),
                    self.exchange_kind(),
                    ExchangeDeclareOptions {
                        passive: self.settings.exchange_passive,
                        durable: self.settings.exchange_durable,
                        auto_delete: self.settings.exchange_auto_delete,
                        ..Default::default()
                    },
                    FieldTable::default(),
                )
                .await
                .map_err(|error| {
                    laravel::Error::msg(format!(
                        "RabbitMQ exchange_declare `{}` failed: {error}",
                        self.settings.exchange
                    ))
                })?;
        }

        channel
            .queue_declare(
                queue.into(),
                QueueDeclareOptions {
                    durable: true,
                    ..Default::default()
                },
                FieldTable::default(),
            )
            .await
            .map_err(|error| {
                laravel::Error::msg(format!("RabbitMQ queue_declare `{queue}` failed: {error}"))
            })?;

        if !self.settings.exchange.is_empty() {
            channel
                .queue_bind(
                    queue.into(),
                    self.settings.exchange.as_str().into(),
                    queue.into(),
                    QueueBindOptions::default(),
                    FieldTable::default(),
                )
                .await
                .map_err(|error| {
                    laravel::Error::msg(format!("RabbitMQ queue_bind `{queue}` failed: {error}"))
                })?;
        }

        Ok(())
    }

    /// Publish an already-encoded payload (PHP envelope or raw JSON) onto `queue`.
    pub(crate) async fn push_raw(
        &self,
        queue: &str,
        payload: String,
        delay: Duration,
    ) -> laravel::Result<()> {
        let channel = self.channel().await?;
        self.ensure_topology(&channel, queue).await?;

        let mut properties = BasicProperties::default()
            .with_delivery_mode(2) // persistent
            .with_content_type("application/json".into());

        if let Some(id) = serde_json::from_str::<Value>(&payload)
            .ok()
            .and_then(|value| value.get("uuid").or_else(|| value.get("id")).and_then(Value::as_str).map(str::to_owned))
        {
            properties = properties.with_message_id(id.into());
        }

        if delay.is_zero() {
            channel
                .basic_publish(
                    self.settings.exchange.as_str().into(),
                    queue.into(),
                    BasicPublishOptions::default(),
                    payload.as_bytes(),
                    properties,
                )
                .await
                .map_err(|error| laravel::Error::msg(format!("RabbitMQ basic_publish failed: {error}")))?
                .await
                .map_err(|error| laravel::Error::msg(format!("RabbitMQ publish confirm failed: {error}")))?;
        } else {
            let ttl_ms = delay.as_millis().min(u32::MAX as u128) as u32;
            let expires_ms = ttl_ms.saturating_add(60_000);
            let delay_queue = format!("{queue}.delay.{ttl_ms}");

            let mut args = FieldTable::default();
            args.insert(
                "x-dead-letter-exchange".into(),
                AMQPValue::LongString(LongString::from("")),
            );
            args.insert(
                "x-dead-letter-routing-key".into(),
                AMQPValue::LongString(LongString::from(queue)),
            );
            args.insert("x-message-ttl".into(), AMQPValue::LongUInt(ttl_ms));
            args.insert("x-expires".into(), AMQPValue::LongUInt(expires_ms));

            channel
                .queue_declare(
                    delay_queue.as_str().into(),
                    QueueDeclareOptions {
                        durable: true,
                        ..Default::default()
                    },
                    args,
                )
                .await
                .map_err(|error| {
                    laravel::Error::msg(format!(
                        "RabbitMQ delay queue_declare `{delay_queue}` failed: {error}"
                    ))
                })?;

            channel
                .basic_publish(
                    "".into(),
                    delay_queue.as_str().into(),
                    BasicPublishOptions::default(),
                    payload.as_bytes(),
                    properties,
                )
                .await
                .map_err(|error| {
                    laravel::Error::msg(format!("RabbitMQ delayed publish failed: {error}"))
                })?
                .await
                .map_err(|error| {
                    laravel::Error::msg(format!("RabbitMQ delayed confirm failed: {error}"))
                })?;
        }

        Ok(())
    }
}

impl Driver for RabbitMqDriver {
    type Job = PhpRabbitMqJob;

    async fn push(&self, queue: &str, payload: String, delay: Duration) -> laravel::Result<()> {
        let payload = to_php_payload(&payload).unwrap_or(payload);
        self.push_raw(queue, payload, delay).await
    }

    async fn reserve(&self, queues: &[String]) -> laravel::Result<Option<PhpRabbitMqJob>> {
        for queue in queues {
            let channel = self.channel().await?;
            self.ensure_topology(&channel, queue).await?;

            if let Some(delivery) = channel
                .basic_get(queue.as_str().into(), BasicGetOptions { no_ack: false })
                .await
                .map_err(|error| laravel::Error::msg(format!("RabbitMQ basic_get failed: {error}")))?
            {
                let delivery_tag = delivery.delivery_tag;
                let raw_payload = String::from_utf8_lossy(&delivery.data).into_owned();
                let attempts = attempt_count(&raw_payload);
                let (rust_payload, php_payload) = split_payload(raw_payload);

                return Ok(Some(PhpRabbitMqJob::new(
                    self.clone(),
                    channel,
                    delivery_tag,
                    self.connection_name.clone(),
                    queue.clone(),
                    rust_payload,
                    php_payload,
                    attempts,
                )));
            }
        }

        Ok(None)
    }

    async fn clear(&self, queue: &str) -> laravel::Result<u64> {
        let channel = self.channel().await?;
        let purged = channel
            .queue_purge(queue.into(), QueuePurgeOptions::default())
            .await
            .map_err(|error| laravel::Error::msg(format!("RabbitMQ queue_purge failed: {error}")))?;

        Ok(purged as u64)
    }

    async fn sizes(&self, queue: &str) -> laravel::Result<Option<QueueSizes>> {
        let channel = self.channel().await?;
        let state = channel
            .queue_declare(
                queue.into(),
                QueueDeclareOptions {
                    passive: true,
                    ..Default::default()
                },
                FieldTable::default(),
            )
            .await;

        let pending = match state {
            Ok(info) => info.message_count() as u64,
            Err(_) => 0,
        };

        Ok(Some(QueueSizes {
            pending,
            delayed: 0,
            reserved: 0,
            oldest_pending: None,
            approximate: false,
        }))
    }
}

/// Register the PHP-compatible `rabbitmq` custom queue driver.
pub fn register(registrar: &mut laravel::container::Registrar) {
    registrar
        .queue()
        .extend("rabbitmq", |_app, definition: ConnectionDefinition| {
            let settings = definition.settings::<RabbitMqSettings>().cloned();
            let name = definition.name().to_owned();

            async move {
                let settings = settings?;
                Ok(RabbitMqDriver::new(settings).connection_name(&name))
            }
        });
}
