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

        // The PHP app runs on MySQL with `DB_TIMEZONE=+00:00`; without the same
        // session timezone, `TIMESTAMP` comparisons are off by the server's offset.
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
