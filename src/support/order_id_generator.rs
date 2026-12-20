//! Order id generation (`App\Http\Helper\OrderIdGenerator`).
//!
//! The id is `YYYYMMDD-NNNNN`, from a per-day Redis counter that expires after
//! two days. The key and format must match the PHP app, so ids stay unique
//! while both run side by side.
//!
//! `orders.id` has no primary key in the schema, so an id that is already
//! stored would let a second row share it, and a lookup by id could return
//! either row. The counter can drift behind the table (after a restored
//! backup, or a flushed Redis), so the generator catches the counter up to the
//! highest stored id before taking the next one.

use chrono::Utc;
use laravel::redis::Commands;

use crate::models::Order;

pub struct OrderIdGenerator;

impl OrderIdGenerator {
    /// Generate the next order id for today.
    pub async fn generate() -> laravel::Result<String> {
        let date = Utc::now().format("%Y%m%d").to_string();
        let logical_key = format!("order:counter:{date}");
        let key = crate::services::RedisService::key(&logical_key);

        let mut connection = laravel::redis::connection("default")?;

        // Catch the counter up to the table in one query, then take the next
        // id. The check repeats, because another process may take the id in
        // between; a few tries are plenty.
        for _ in 0..5 {
            // Only the numeric ids the generator itself produces count: the
            // table also holds ids of other shapes, which sort above them.
            // `coalesce` keeps the column non-null when no order exists yet:
            // an empty `max()` is NULL, which the driver cannot decode as i64.
            let highest: i64 = laravel::db::connection("mysql")?
                .query(laravel::db::AssertSqlSafe(format!(
                    "select coalesce(max(cast(substring(id, 10) as unsigned)), 0) from orders where id regexp '^{date}-[0-9]+$'"
                )))
                .scalar()
                .await?
                .unwrap_or(0);
            let highest = highest as isize;

            let current: Option<String> = connection.get(key.as_str()).await?;
            let current = current.and_then(|value| value.parse::<isize>().ok()).unwrap_or(0);
            if current < highest {
                let _set: () = connection.set(key.as_str(), highest.to_string()).await?;
            }

            let sequence: isize = connection.incr(key.as_str(), 1).await?;
            if sequence == highest + 1 {
                connection.expire::<&str>(key.as_str(), 172_800).await?;
            }

            let candidate = format!("{date}-{sequence:05}");
            let taken = Order::query()
                .filter(Order::id.eq(candidate.as_str()))
                .count()
                .await?
                > 0;
            if !taken {
                return Ok(candidate);
            }
        }

        Err(laravel::Error::msg("could not find a free order id"))
    }
}
