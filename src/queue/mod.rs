//! A Redis queue that speaks Laravel's PHP layout, so PHP and Rust workers
//! can take each other's jobs during the cutover.
//!
//! The built-in `redis` driver of laravel-rust stores jobs in a hash-tagged
//! layout without a key prefix (`queues:{default}`), while the PHP app's
//! Redis facade writes `laravel_database_queues:default` (a list) plus
//! `:delayed` / `:reserved` / `:notify`. This driver uses the PHP layout and
//! payloads, so both apps share one queue.

pub mod php_job;
pub mod php_key;
pub mod php_rabbitmq_job;
pub mod php_redis_job;
pub mod php_value;
pub mod rabbitmq_driver;
pub mod redis_driver;

pub use php_job::PhpJob;
pub use php_rabbitmq_job::PhpRabbitMqJob;
pub use php_redis_job::PhpRedisJob;
pub use rabbitmq_driver::RabbitMqDriver;
pub use redis_driver::{PhpRedisDriver, register};
