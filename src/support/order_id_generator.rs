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

        // Fast path: increment the Redis counter directly and only run the
        // expensive REGEXP catch-up scan when the key is cold (sequence == 1)
        // or the generated id already exists in the table.
        for attempt in 0..5 {
            let mut sequence: isize = connection.incr(key.as_str(), 1).await?;
            let is_cold = sequence == 1;

            if is_cold {
                let _expire: bool = connection.expire::<&str>(key.as_str(), 172_800).await?;
            }

            let mut candidate = format!("{date}-{sequence:05}");
            let taken = Order::query()
                .filter(Order::id.eq(candidate.as_str()))
                .exists()
                .await?;

            if !is_cold && !taken {
                return Ok(candidate);
            }

            // Only the numeric ids the generator itself produces count: the
            // table also holds ids of other shapes, which sort above them.
            // `coalesce` keeps the column non-null when no order exists yet:
            // an empty `max()` is NULL, which the driver cannot decode as i64.
            let db = laravel::db::default_connection()?;
            let sql = match db.driver() {
                laravel::db::Driver::Postgres => format!(
                    "select coalesce(max(cast(nullif(substring(id from 10), '') as bigint)), 0) from orders where id ~ '^{date}-[0-9]+$'"
                ),
                _ => format!(
                    "select coalesce(max(cast(substring(id, 10) as unsigned)), 0) from orders where id regexp '^{date}-[0-9]+$'"
                ),
            };
            let highest: i64 = db
                .query(laravel::db::AssertSqlSafe(sql))
                .scalar()
                .await?
                .unwrap_or(0);
            let highest = highest as isize;

            if !taken && sequence > highest {
                return Ok(candidate);
            }

            if sequence <= highest {
                let current: Option<String> = connection.get(key.as_str()).await?;
                let current = current.and_then(|value| value.parse::<isize>().ok()).unwrap_or(0);
                if current < highest {
                    let _set: () = connection.set(key.as_str(), highest.to_string()).await?;
                }

                sequence = connection.incr(key.as_str(), 1).await?;
                let _expire: bool = connection.expire::<&str>(key.as_str(), 172_800).await?;
                candidate = format!("{date}-{sequence:05}");

                let retry_taken = Order::query()
                    .filter(Order::id.eq(candidate.as_str()))
                    .exists()
                    .await?;
                if !retry_taken {
                    return Ok(candidate);
                }
            } else if attempt == 4 {
                break;
            }
        }

        Err(laravel::Error::msg("could not find a free order id"))
    }
}
