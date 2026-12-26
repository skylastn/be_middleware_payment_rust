//! The application's configuration sections.
//!
//! Every section reads from the environment, and every value is read through
//! `config()` rather than `env()` so the application keeps working when the
//! configuration is cached.

pub mod cors;
pub mod database;
pub mod logging;
pub mod mail;
pub mod rabbitmq;
pub mod redis;
pub mod services;

use laravel::config::{Config, Env};

/// Register the application's config sections with the framework.
pub fn register(config: &mut Config, env: &Env) {
    config.set(database::database(env));
    // The app section may already be resolved, so its URL is read from the config.
    let app_url = config
        .get::<laravel::config::app::App>()
        .map(|app| app.url.clone())
        .or_else(|| env.get::<String>("APP_URL"))
        .unwrap_or_default();
    config.cors = cors::cors(env, &app_url);
    config.set(services::services(env));
    logging::register(config);
    mail::register(config, env);
    queue::register(config, env);
    cache::register(config);
}

/// PHP's Redis cache store builds a key as the Redis facade prefix
/// (`laravel_database_`) followed by the cache prefix (`laravel_cache_`).
/// laravel-rust's cache repository applies only `cache.prefix`, so when the
/// default cache store is Redis, add the facade prefix to it.
mod cache {
    use laravel::config::Config;
    use laravel::config::cache::StoreConfig;

    pub fn register(config: &mut Config) {
        let redis = matches!(
            config.cache.stores.get(config.cache.default.as_str()),
            Some(StoreConfig::Redis(_))
        );
        if redis {
            let facade = crate::config::redis::redis_key_prefix_from(config);
            config.cache.prefix = format!("{facade}{}", config.cache.prefix);
        }
    }
}

/// The queue settings PHP's `config/queue.php` reads.
mod queue {
    use laravel::config::{Config, Env};
    use laravel::config::queue::ConnectionConfig;

    /// PHP's `redis` queue connection blocks up to `REDIS_QUEUE_BLOCK_FOR`
    /// seconds (default 5) for a job. Laravel-rust's `RedisQueue::from_env`
    /// doesn't read that variable, so read it here.
    pub fn register(config: &mut Config, env: &Env) {
        let block_for: Option<u64> = env.get("REDIS_QUEUE_BLOCK_FOR");
        if let Some(redis) = config.queue.connections.get_mut("redis")
            && let ConnectionConfig::Redis(redis) = redis
        {
            redis.block_for = Some(match block_for {
                Some(seconds) => std::time::Duration::from_secs(seconds).into(),
                None => std::time::Duration::from_secs(5).into(),
            });
        }

        // Register PHP-compatible RabbitMQ connection so `QUEUE_CONNECTION=rabbitmq`
        // works out of the box with the same `RABBITMQ_*` variables.
        let rabbitmq = crate::config::rabbitmq::RabbitMqSettings::from_env(env);
        let default_queue = rabbitmq.queue.clone();
        config.queue.add_connection(
            "rabbitmq",
            ConnectionConfig::custom("rabbitmq")
                .queue(default_queue)
                .settings(rabbitmq),
        );
    }
}
