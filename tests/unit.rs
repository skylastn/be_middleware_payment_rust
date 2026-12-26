//! Unit tests separated from `src/` for a clean layout like PHP's `tests/Unit`.

#[path = "unit/config_database.rs"]
mod config_database;
#[path = "unit/config_rabbitmq.rs"]
mod config_rabbitmq;
#[path = "unit/config_redis.rs"]
mod config_redis;
#[path = "unit/queue_php_value.rs"]
mod queue_php_value;
