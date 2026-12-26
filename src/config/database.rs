//! The database connection, read from the same environment the PHP app uses.

use laravel::config::database::{ConnectionConfig, Database, MySqlOptions, PostgresOptions};
use laravel::config::{self, Env};

#[config::section]
pub fn database(env: &Env) -> Database {
    let driver = env
        .get::<String>("DB_CONNECTION")
        .map(|value| value.trim().to_ascii_lowercase())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "mysql".into());

    let host = env.get::<String>("DB_HOST").unwrap_or_else(|| "127.0.0.1".into());
    let db_name = env
        .get::<String>("DB_DATABASE")
        .unwrap_or_else(|| "middleware_payment".into());
    let password = env
        .get::<String>("DB_PASSWORD")
        .filter(|password| !password.is_empty() && password != "null");

    let mut database = Database::default();

    if matches!(driver.as_str(), "pgsql" | "postgres") {
        let mut options = PostgresOptions::new()
            .host(host)
            .port(env.get::<u16>("DB_PORT").unwrap_or(5432))
            .username(env.get::<String>("DB_USERNAME").unwrap_or_else(|| "postgres".into()))
            .database(db_name);
        if let Some(password) = password {
            options = options.password(password);
        }

        // `laravel-rust` encodes and decodes timestamps strictly in UTC, so the
        // DB session must stay UTC; API responses are formatted in `APP_TIMEZONE`.
        database.default = "pgsql".into();
        database
            .add_connection(
                "pgsql",
                ConnectionConfig::postgres(options).initialize("SET TIME ZONE 'UTC'"),
            )
            .apply_env(env);
    } else {
        let mut options = MySqlOptions::new()
            .host(host)
            .port(env.get::<u16>("DB_PORT").unwrap_or(3306))
            .username(env.get::<String>("DB_USERNAME").unwrap_or_else(|| "root".into()))
            .database(db_name);
        if let Some(password) = password {
            options = options.password(password);
        }

        // `laravel-rust`'s MySQL driver converts every `Timestamp` with
        // `Offset::UTC` on both encode and decode. Overriding `time_zone` to a
        // non-UTC offset shifts `TIMESTAMP` columns by that offset against PHP.
        // Keep the session in UTC; `FormatHelper::format_timestamp` applies `APP_TIMEZONE`.
        database.default = "mysql".into();
        database
            .add_connection(
                "mysql",
                ConnectionConfig::mysql(options).initialize("SET time_zone = '+00:00'"),
            )
            .apply_env(env);
    }

    database
}

/// Allow only safe timezone tokens (e.g. `+07:00`, `-05:00`, `UTC`, `Asia/Jakarta`).
pub fn sanitize_timezone(raw: &str) -> String {
    let trimmed = raw.trim();
    let valid = !trimmed.is_empty()
        && trimmed.len() <= 64
        && trimmed
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'-' | b':' | b'/' | b'_'));

    if valid {
        trimmed.to_owned()
    } else {
        String::new()
    }
}
