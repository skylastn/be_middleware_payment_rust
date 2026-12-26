//! A job reserved from the PHP-compatible RabbitMQ queue.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use lapin::options::BasicAckOptions;
use laravel::queue::{Failed, Reservation, ReservedJob};
use serde_json::Value;

use crate::queue::rabbitmq_driver::RabbitMqDriver;

/// A job reserved from a RabbitMQ queue (`basic.get` with manual ack).
pub struct PhpRabbitMqJob {
    driver: RabbitMqDriver,
    channel: lapin::Channel,
    delivery_tag: u64,
    settled: Arc<AtomicBool>,
    connection_name: String,
    queue: String,
    /// The payload the worker decodes: laravel-rust's own format.
    payload: String,
    /// The Laravel PHP envelope, kept for releases and `failed_jobs`.
    php_payload: String,
    attempts: u32,
}

impl PhpRabbitMqJob {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        driver: RabbitMqDriver,
        channel: lapin::Channel,
        delivery_tag: u64,
        connection_name: String,
        queue: String,
        payload: String,
        php_payload: String,
        attempts: u32,
    ) -> Self {
        Self {
            driver,
            channel,
            delivery_tag,
            settled: Arc::new(AtomicBool::new(false)),
            connection_name,
            queue,
            payload,
            php_payload,
            attempts,
        }
    }

    async fn ack_once(&self) -> laravel::Result<Reservation> {
        if self.settled.swap(true, Ordering::SeqCst) {
            return Ok(Reservation::Lost);
        }

        self.channel
            .basic_ack(self.delivery_tag, BasicAckOptions::default())
            .await
            .map_err(|error| laravel::Error::msg(format!("RabbitMQ basic_ack failed: {error}")))?;

        Ok(Reservation::Held)
    }

    fn bumped_php_payload(&self) -> String {
        let Ok(mut value) = serde_json::from_str::<Value>(&self.php_payload) else {
            return self.php_payload.clone();
        };
        if let Some(object) = value.as_object_mut() {
            object.insert(String::from("attempts"), Value::from(self.attempts));
        }

        value.to_string()
    }
}

impl ReservedJob for PhpRabbitMqJob {
    fn queue(&self) -> &str {
        &self.queue
    }

    fn payload(&self) -> &str {
        &self.payload
    }

    fn attempts(&self) -> u32 {
        self.attempts
    }

    async fn renew(&self) -> laravel::Result<Reservation> {
        // AMQP keeps the message unacked as long as the channel stays open.
        if self.settled.load(Ordering::SeqCst) {
            Ok(Reservation::Lost)
        } else {
            Ok(Reservation::Held)
        }
    }

    async fn delete(&self) -> laravel::Result<Reservation> {
        self.ack_once().await
    }

    async fn release(&self, delay: Duration) -> laravel::Result<Reservation> {
        if self.settled.load(Ordering::SeqCst) {
            return Ok(Reservation::Lost);
        }

        // Republish first so a publish failure never loses the message.
        self.driver
            .push_raw(&self.queue, self.bumped_php_payload(), delay)
            .await?;

        self.ack_once().await
    }

    async fn fail(&self, error: &laravel::Error) -> laravel::Result<Failed> {
        if !matches!(self.ack_once().await?, Reservation::Held) {
            return Ok(Failed::Lost);
        }

        let uuid = serde_json::from_str::<Value>(&self.php_payload)
            .ok()
            .and_then(|payload| payload.get("uuid").and_then(Value::as_str).map(str::to_owned))
            .unwrap_or_else(|| laravel::str::uuid7().to_string());

        laravel::db::table("failed_jobs")
            .filter(laravel::db::col("uuid").eq(uuid.as_str()))
            .delete()
            .await?;

        laravel::db::table("failed_jobs")
            .insert(laravel::db::values! {
                uuid: uuid,
                connection: self.connection_name.as_str(),
                queue: self.queue.as_str(),
                payload: self.php_payload.as_str(),
                exception: error.to_string(),
                failed_at: laravel::now().strftime("%Y-%m-%d %H:%M:%S").to_string(),
            })
            .await?;

        Ok(Failed::Kept)
    }
}
