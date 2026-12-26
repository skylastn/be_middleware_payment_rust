//! RabbitMQ connection settings (`config/queue.php` `connections.rabbitmq`).

use laravel::config::Env;

use crate::config::redis::percent_encode_userinfo;

/// Settings for the PHP-compatible RabbitMQ queue driver.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RabbitMqSettings {
    pub url: Option<String>,
    pub host: String,
    pub port: u16,
    pub vhost: String,
    pub username: String,
    pub password: String,
    pub queue: String,
    pub exchange: String,
    pub exchange_type: String,
    pub exchange_passive: bool,
    pub exchange_durable: bool,
    pub exchange_auto_delete: bool,
    pub retry_after: u64,
}

impl RabbitMqSettings {
    pub fn from_env(env: &Env) -> Self {
        Self {
            url: env
                .get::<String>("RABBITMQ_URL")
                .filter(|value| !value.trim().is_empty()),
            host: env
                .get::<String>("RABBITMQ_HOST")
                .filter(|value| !value.trim().is_empty())
                .unwrap_or_else(|| String::from("localhost")),
            port: env.get::<u16>("RABBITMQ_PORT").unwrap_or(5672),
            vhost: env
                .get::<String>("RABBITMQ_VHOST")
                .filter(|value| !value.is_empty())
                .unwrap_or_else(|| String::from("/")),
            username: env
                .get::<String>("RABBITMQ_USERNAME")
                .filter(|value| !value.is_empty())
                .unwrap_or_else(|| String::from("guest")),
            password: env
                .get::<String>("RABBITMQ_PASSWORD")
                .unwrap_or_else(|| String::from("guest")),
            queue: env
                .get::<String>("RABBITMQ_QUEUE")
                .filter(|value| !value.trim().is_empty())
                .unwrap_or_else(|| String::from("default")),
            exchange: env
                .get::<String>("RABBITMQ_EXCHANGE")
                .unwrap_or_else(|| String::from("default")),
            exchange_type: env
                .get::<String>("RABBITMQ_EXCHANGE_TYPE")
                .filter(|value| !value.trim().is_empty())
                .unwrap_or_else(|| String::from("direct")),
            exchange_passive: env.get::<bool>("RABBITMQ_EXCHANGE_PASSIVE").unwrap_or(false),
            exchange_durable: env.get::<bool>("RABBITMQ_EXCHANGE_DURABLE").unwrap_or(true),
            exchange_auto_delete: env.get::<bool>("RABBITMQ_EXCHANGE_AUTO_DELETE").unwrap_or(false),
            retry_after: env.get::<u64>("RABBITMQ_RETRY_AFTER").unwrap_or(90),
        }
    }

    /// Build the AMQP URI with percent-encoded userinfo and vhost.
    pub fn amqp_url(&self) -> String {
        if let Some(url) = &self.url {
            return url.clone();
        }

        let user = percent_encode_userinfo(&self.username);
        let pass = percent_encode_userinfo(&self.password);
        let vhost = percent_encode_userinfo(&self.vhost);

        format!("amqp://{user}:{pass}@{}:{}/{vhost}", self.host, self.port)
    }
}
