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
        redis.add_connection(
            "default",
            ConnectionConfig::new(url.clone()).database(redis_default_db(env)),
        );
        redis.add_connection(
            "cache",
            ConnectionConfig::new(url).database(redis_cache_db(env)),
        );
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
        Some(password) => {
            let encoded = percent_encode_userinfo(&password);
            format!("redis://:{encoded}@{host}:{port}")
        }
        None => format!("redis://{host}:{port}"),
    })
}

/// Percent-encode a Redis password for RFC 3986 URI userinfo so characters
/// like `@`, `:`, `!`, `/`, `#`, `?`, `%`, or spaces never break URL parsing.
pub fn percent_encode_userinfo(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(byte as char);
        } else {
            out.push('%');
            out.push(char::from(b"0123456789ABCDEF"[(byte >> 4) as usize]));
            out.push(char::from(b"0123456789ABCDEF"[(byte & 0x0F) as usize]));
        }
    }
    out
}

/// Default Redis database index (`REDIS_DB`, matching PHP's default `0`).
pub fn redis_default_db(env: &Env) -> u32 {
    env.get("REDIS_DB").unwrap_or(0)
}

/// Cache Redis database index (`REDIS_CACHE_DB`, matching PHP's default `1`),
/// independent of `REDIS_DB` so cache flushes never wipe queues, sessions, or
/// order counters.
pub fn redis_cache_db(env: &Env) -> u32 {
    env.get("REDIS_CACHE_DB").unwrap_or(1)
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
