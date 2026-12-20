//! The Redis connection, read from the same environment the PHP app uses.
//!
//! The PHP app splits Redis settings across `REDIS_HOST`, `REDIS_PORT`,
//! `REDIS_PASSWORD`, and `REDIS_DB`; Laravel Rust reads a single `REDIS_URL`.
//! This section builds that URL, so both processes talk to the same server
//! and database.

use laravel::config::redis::{ConnectionConfig, Redis};
use laravel::config::{self, Env};

#[config::section]
pub fn redis(env: &Env) -> Redis {
    let mut redis = Redis::from_env(env);

    if let Some(url) = redis_url(env) {
        redis.add_connection("default", ConnectionConfig::new(url.clone()).database(redis_db(env, 0)));
        redis.add_connection("cache", ConnectionConfig::new(url).database(redis_db(env, env.get("REDIS_CACHE_DB").unwrap_or(1))));
    }

    redis
}

/// The Redis URL from the environment, or from the PHP-style variables.
pub fn redis_url(env: &Env) -> Option<String> {
    if let Some(url) = env.get::<String>("REDIS_URL") {
        return Some(url);
    }

    let host = env.get::<String>("REDIS_HOST")?;
    let port: u16 = env.get("REDIS_PORT").unwrap_or(6379);
    let password = env
        .get::<String>("REDIS_PASSWORD")
        .filter(|password| !password.is_empty() && password != "null");

    Some(match password {
        Some(password) => format!("redis://:{password}@{host}:{port}"),
        None => format!("redis://{host}:{port}"),
    })
}

fn redis_db(env: &Env, fallback: u32) -> u32 {
    env.get("REDIS_DB").unwrap_or(fallback)
}

/// The key prefix Laravel's Redis facade adds to every key it touches.
///
/// `config/database.php` sets `'prefix' => env('REDIS_PREFIX',
/// Str::slug(env('APP_NAME', 'laravel'), '_').'_database_')`. Both apps must
/// use the same prefix when they share the database during the cutover.
pub fn redis_key_prefix() -> String {
    redis_key_prefix_from(laravel::config().as_ref())
}

/// The same prefix, read from a configuration value instead of the ambient
/// application. Drivers built before a request context use this.
pub fn redis_key_prefix_from(config: &laravel::config::Config) -> String {
    let configured = config
        .get::<crate::config::services::Services>()
        .and_then(|services| services.redis_prefix.clone());
    if let Some(prefix) = configured {
        return prefix;
    }

    format!("{}_database_", laravel::str::Str::slug_with(config.app.name.as_str(), "_"))
}

#[cfg(test)]
mod tests {
    use laravel::str::Str;

    #[test]
    fn the_prefix_has_laravels_shape() {
        // `Str::slug($name, '_')` as Laravel's `database.php` computes it.
        assert_eq!("My App".slug_with("_"), "my_app");
        assert_eq!("Payment Middleware 2".slug_with("_"), "payment_middleware_2");
        assert_eq!("A.B/C".slug_with("_"), "abc");
        assert_eq!("".slug_with("_"), "");
    }
}
