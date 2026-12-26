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
        let tz = db_timezone(env, "UTC");
        let mut options = PostgresOptions::new()
            .host(host)
            .port(env.get::<u16>("DB_PORT").unwrap_or(5432))
            .username(env.get::<String>("DB_USERNAME").unwrap_or_else(|| "postgres".into()))
            .database(db_name);
        if let Some(password) = password {
            options = options.password(password);
        }

        database.default = "pgsql".into();
        database
            .add_connection(
                "pgsql",
                ConnectionConfig::postgres(options)
                    .initialize(laravel::db::AssertSqlSafe(format!("SET TIME ZONE '{tz}'"))),
            )
            .apply_env(env);
    } else {
        let tz = db_timezone(env, "+00:00");
        let mut options = MySqlOptions::new()
            .host(host)
            .port(env.get::<u16>("DB_PORT").unwrap_or(3306))
            .username(env.get::<String>("DB_USERNAME").unwrap_or_else(|| "root".into()))
            .database(db_name);
        if let Some(password) = password {
            options = options.password(password);
        }

        // Honor DB_TIMEZONE (defaulting to UTC/+00:00) so TIMESTAMP comparisons
        // match the PHP app's session timezone.
        database.default = "mysql".into();
        database
            .add_connection(
                "mysql",
                ConnectionConfig::mysql(options)
                    .initialize(laravel::db::AssertSqlSafe(format!("SET time_zone = '{tz}'"))),
            )
            .apply_env(env);
    }

    database
}

fn db_timezone(env: &Env, default: &str) -> String {
    env.get::<String>("DB_TIMEZONE")
        .as_deref()
        .map(sanitize_timezone)
        .filter(|tz| !tz.is_empty())
        .unwrap_or_else(|| default.to_owned())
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
