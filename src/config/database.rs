//! The database connection, read from the same environment the PHP app uses.

use laravel::config::database::{ConnectionConfig, Database, MySqlOptions};
use laravel::config::{self, Env};

#[config::section]
pub fn database(env: &Env) -> Database {
    let options = MySqlOptions::new()
        .host(env.get::<String>("DB_HOST").unwrap_or_else(|| "127.0.0.1".into()))
        .port(env.get::<u16>("DB_PORT").unwrap_or(3306))
        .username(env.get::<String>("DB_USERNAME").unwrap_or_else(|| "root".into()))
        .database(env.get::<String>("DB_DATABASE").unwrap_or_else(|| "middleware_payment".into()));

    let options = match env.get::<String>("DB_PASSWORD") {
        Some(password) if !password.is_empty() && password != "null" => options.password(password),
        _ => options,
    };

    // The PHP app runs on MySQL; Laravel Rust defaults to PostgreSQL.
    let mut database = Database {
        default: "mysql".into(),
        ..Database::default()
    };
    database
        .add_connection(
            "mysql",
            // The PHP app runs with `DB_TIMEZONE=+00:00`; without the same session
            // timezone, `TIMESTAMP` comparisons are off by the server's offset.
            ConnectionConfig::mysql(options).initialize("SET time_zone = '+00:00'"),
        )
        .apply_env(env);

    database
}
