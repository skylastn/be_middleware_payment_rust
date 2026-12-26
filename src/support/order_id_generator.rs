//! Order id generation (`App\Http\Helper\OrderIdGenerator`).
//!
//! The id is `YYYYMMDD-NNNNN`, from a per-day Redis counter that expires after
//! two days. The key and format must match the PHP app, so ids stay unique
//! while both run side by side.
//!
//! Fast path: a single atomic Lua `INCR` when the counter exists (0 DB queries,
//! safe for high TPS and hundreds of millions of rows). When the key is cold
//! (new day or flushed Redis), a short-lived lock serializes a prefix-bounded
//! `MAX` catch-up query against `orders` so concurrent callers cannot stampede
//! the database or grab sequence `2` before initialization completes.

use std::time::Duration;

use chrono::Utc;
use laravel::redis::Commands;

const KEY_TTL_SECONDS: u64 = 172_800; // 2 days
const LOCK_TTL_SECONDS: u64 = 10;
const MAX_INIT_WAIT_ATTEMPTS: usize = 50;
const INCR_IF_EXISTS_SCRIPT: &str =
    "if redis.call('EXISTS', KEYS[1]) == 1 then return redis.call('INCR', KEYS[1]) else return false end";

pub struct OrderIdGenerator;

impl OrderIdGenerator {
    /// Generate the next order id for today.
    pub async fn generate() -> laravel::Result<String> {
        let date = Utc::now().format("%Y%m%d").to_string();
        let key = crate::services::RedisService::key(&format!("order:counter:{date}"));
        let lock_key = crate::services::RedisService::key(&format!("order:counter:lock:{date}"));

        let mut connection = laravel::redis::connection("default")?;

        for _ in 0..MAX_INIT_WAIT_ATTEMPTS {
            // Atomic warm path: 1 Redis round-trip, 0 DB queries.
            let sequence: Option<i64> = connection
                .command::<Option<i64>>("EVAL")
                .arg(INCR_IF_EXISTS_SCRIPT)
                .arg(1)
                .arg(key.as_str())
                .await?;
            if let Some(sequence) = sequence {
                return Ok(format!("{date}-{sequence:05}"));
            }

            // Cold key: take a short init lock so only one caller queries the DB.
            let locked: Option<String> = connection
                .command::<Option<String>>("SET")
                .arg(lock_key.as_str())
                .arg("1")
                .arg("EX")
                .arg(LOCK_TTL_SECONDS)
                .arg("NX")
                .await?;

            if locked.is_some() {
                let result = Self::highest_sequence_for_date(&date).await;
                let highest = match result {
                    Ok(value) => value,
                    Err(error) => {
                        let _deleted: usize = connection.del(lock_key.as_str()).await.unwrap_or(0);
                        return Err(error);
                    }
                };
                let next = highest + 1;

                let initialized: Option<String> = connection
                    .command::<Option<String>>("SET")
                    .arg(key.as_str())
                    .arg(next.to_string())
                    .arg("EX")
                    .arg(KEY_TTL_SECONDS)
                    .arg("NX")
                    .await?;
                let _deleted: usize = connection.del(lock_key.as_str()).await.unwrap_or(0);

                if initialized.is_some() {
                    return Ok(format!("{date}-{next:05}"));
                }

                // Another writer initialized the key between our EVAL and SET NX.
                continue;
            }

            tokio::time::sleep(Duration::from_millis(10)).await;
        }

        Err(laravel::Error::msg("could not initialize order id counter"))
    }

    /// Prefix-bounded MAX sequence for `date` so `REGEXP`/`~` only inspects
    /// today's PRIMARY KEY range rather than scanning hundreds of millions of rows.
    async fn highest_sequence_for_date(date: &str) -> laravel::Result<i64> {
        let db = laravel::db::default_connection()?;
        let sql = match db.driver() {
            laravel::db::Driver::Postgres => format!(
                "select coalesce(max(cast(nullif(substring(id from 10), '') as bigint)), 0) from orders where id like '{date}-%' and id ~ '^{date}-[0-9]+$'"
            ),
            _ => format!(
                "select coalesce(max(cast(substring(id, 10) as unsigned)), 0) from orders where id like '{date}-%' and id regexp '^{date}-[0-9]+$'"
            ),
        };

        Ok(db
            .query(laravel::db::AssertSqlSafe(sql))
            .scalar()
            .await?
            .unwrap_or(0))
    }
}
