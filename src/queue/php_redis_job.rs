//! A job reserved from the PHP-layout Redis queue.

use laravel::queue::{Failed, Reservation, ReservedJob};
use serde_json::Value;

use std::time::Duration;

use crate::queue::redis_driver::{Keys, RENEW, RELEASE, RETRY_AFTER_SECONDS, unix_seconds};

/// A job reserved from the PHP-layout Redis queue.
pub struct PhpRedisJob {
    connection: laravel::redis::Connection,
    /// The queue connection's name, as PHP writes it to `failed_jobs`.
    connection_name: String,
    queue: String,
    prefix: String,
    /// The payload the worker decodes: laravel-rust's own format.
    payload: String,
    /// The Laravel PHP envelope, kept for the `failed_jobs` row.
    php_payload: String,
    /// The JSON stored in the `:reserved` sorted set, which settling removes.
    reserved: String,
    attempts: u32,
}

impl PhpRedisJob {
    /// Assemble a reserved job from the pop answer.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        connection: laravel::redis::Connection,
        connection_name: String,
        queue: String,
        prefix: String,
        payload: String,
        php_payload: String,
        reserved: String,
        attempts: u32,
    ) -> Self {
        Self {
            connection,
            connection_name,
            queue,
            prefix,
            payload,
            php_payload,
            reserved,
            attempts,
        }
    }

    fn keys(&self) -> Keys {
        Keys::new(&self.prefix, &self.queue)
    }
}

impl ReservedJob for PhpRedisJob {
    fn queue(&self) -> &str {
        &self.queue
    }

    fn payload(&self) -> &str {
        &self.payload
    }

    fn attempts(&self) -> u32 {
        self.attempts
    }

    async fn renew(&self) -> laravel::Result<Reservation> {
        let keys = self.keys();
        let reserved_at = unix_seconds().saturating_add(RETRY_AFTER_SECONDS as i64);

        // Re-score the reservation, if this worker still owns it.
        let renewed: i64 = self
            .connection
            .eval(RENEW)
            .key(keys.reserved())
            .arg(&self.reserved)
            .arg(reserved_at)
            .await?;

        Ok(if renewed > 0 {
            Reservation::Held
        } else {
            Reservation::Lost
        })
    }

    async fn delete(&self) -> laravel::Result<Reservation> {
        let keys = self.keys();
        let removed: i64 = self
            .connection
            .command("ZREM")
            .arg(keys.reserved())
            .arg(&self.reserved)
            .await?;

        Ok(if removed > 0 {
            Reservation::Held
        } else {
            Reservation::Lost
        })
    }

    async fn release(&self, delay: Duration) -> laravel::Result<Reservation> {
        let keys = self.keys();
        let available_at = unix_seconds().saturating_add(delay.as_secs() as i64);

        let released: i64 = self
            .connection
            .eval(RELEASE)
            .key(keys.delayed())
            .key(keys.reserved())
            .arg(&self.reserved)
            .arg(available_at)
            .await?;

        Ok(if released > 0 {
            Reservation::Held
        } else {
            Reservation::Lost
        })
    }

    async fn fail(&self, error: &laravel::Error) -> laravel::Result<Failed> {
        // Laravel's database-uuids failer stores the PHP payload and exception.
        // Return `Kept` so the framework doesn't also write its own
        // `failed_jobs` row, whose columns differ from PHP's table.
        if !matches!(self.delete().await?, Reservation::Held) {
            return Ok(Failed::Lost);
        }

        let uuid = serde_json::from_str::<Value>(&self.php_payload)
            .ok()
            .and_then(|payload| payload.get("uuid").and_then(Value::as_str).map(str::to_owned))
            .unwrap_or_else(|| laravel::str::uuid7().to_string());

        laravel::db::table("failed_jobs")
            .filter(laravel::db::col("uuid").eq(uuid.as_str()))
            .delete()
            .await?;

        laravel::db::table("failed_jobs")
            .insert(laravel::db::values! {
                uuid: uuid,
                connection: self.connection_name.as_str(),
                queue: self.queue.as_str(),
                payload: self.php_payload.as_str(),
                exception: error.to_string(),
                failed_at: laravel::now().strftime("%Y-%m-%d %H:%M:%S").to_string(),
            })
            .await?;

        Ok(Failed::Kept)
    }
}
