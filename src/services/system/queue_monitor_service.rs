//! Queue monitoring for the backoffice (`QueueMonitorService`).
//!
//! Reads the same stores as the PHP app: the Redis lists and sorted sets of the
//! `redis` driver, and the `jobs` / `failed_jobs` tables of the `database`
//! driver. The payload format is Laravel's, so jobs queued by either process
//! are listed the same way.

use laravel::redis::Commands;
use crate::models::response::queue::{FailedJob, QueueOverview, QueuedJob};
use serde_json::Value;

/// Both pending-list key layouts: Laravel PHP uses `queues:{queue}`, while the
/// Rust queue driver uses a hash-tagged `queues:{{queue}}`.
///
/// The monitor reads the bare layout and the prefixed one PHP actually writes
/// (`REDIS_PREFIX + queues:{queue}`); `monitor_keys` builds both.
pub fn pending_keys(queue: &str) -> [String; 2] {
    [format!("queues:{queue}"), format!("queues:{{{queue}}}")]
}

/// Sorted-set keys (delayed and reserved) in both layouts.
pub fn set_keys(queue: &str, suffix: &str) -> [String; 2] {
    [format!("queues:{queue}:{suffix}"), format!("queues:{{{queue}}}:{suffix}")]
}

/// Every key the monitor must read for one logical queue key: the bare
/// layout, the Rust hash-tagged layout, and the prefixed key PHP's Redis
/// facade actually writes (`REDIS_PREFIX` + the bare key).
fn keys_for(queue: &str, suffix: &str) -> Vec<String> {
    let mut keys = Vec::new();
    for logical in pending_keys(queue).into_iter().chain(
        if suffix.is_empty() {
            Vec::new()
        } else {
            vec![format!("queues:{queue}:{suffix}"), format!("queues:{{{queue}}}:{suffix}")]
        },
    ) {
        keys.push(crate::services::RedisService::key(&logical));
        keys.push(logical);
    }
    keys.sort();
    keys.dedup();
    keys
}

/// The number of waiting jobs across every layout and the PHP prefix.
pub async fn pending_count(queue: &str) -> i64 {
    let Ok(mut connection) = laravel::redis::connection("default") else {
        return 0;
    };

    let mut total = 0;
    for key in keys_for(queue, "") {
        total += connection.llen(key).await.unwrap_or(0) as i64;
    }

    total
}

pub struct QueueMonitorService;

impl QueueMonitorService {
    /// Counts for the configured queue driver plus the Redis server details.
    pub async fn overview() -> laravel::Result<QueueOverview> {
        let queue_config = &laravel::config().queue;
        let driver = queue_config.default.clone();
        let default_queue = "default".to_owned();

        let mut overview = QueueOverview {
            driver: driver.clone(),
            default_queue: default_queue.clone(),
            details: Value::Object(Default::default()),
            timestamp: laravel::now().to_string(),
            ..QueueOverview::default()
        };

        overview.failed = failed_jobs_count().await.unwrap_or(0);

        match driver.as_str() {
            "redis" => {
                if let Ok(mut connection) = laravel::redis::connection("default") {
                    // Every layout is read: the PHP-prefixed key, the bare one,
                    // and the Rust hash-tagged one.
                    for key in keys_for(&default_queue, "") {
                        overview.pending += connection.llen(key).await.unwrap_or(0) as i64;
                    }
                    for key in keys_for(&default_queue, "delayed") {
                        overview.scheduled += connection.zcard(key).await.unwrap_or(0) as i64;
                    }
                    for key in keys_for(&default_queue, "reserved") {
                        overview.reserved += connection.zcard(key).await.unwrap_or(0) as i64;
                    }

                    // INFO answers one bulk string of `field:value` lines,
                    // so it is parsed here rather than decoded as a map.
                    let info = connection
                        .command::<String>("INFO")
                        .await
                        .map(|text| parse_info(&text))
                        .unwrap_or_default();

                    overview.details = serde_json::json!({
                        "redis_version": info.get("redis_version").cloned().unwrap_or_else(|| String::from("unknown")),
                        "uptime_in_days": info.get("uptime_in_days").and_then(|value| value.parse::<i64>().ok()).unwrap_or(0),
                        "connected_clients": info.get("connected_clients").and_then(|value| value.parse::<i64>().ok()).unwrap_or(0),
                        "used_memory_human": info.get("used_memory_human").cloned().unwrap_or_else(|| String::from("0M")),
                    });
                }
            }
            "database" => {
                let now = jiff::Timestamp::now().as_second();
                overview.pending = db_jobs_count(false, false, now).await?;
                overview.scheduled = db_jobs_count(false, true, now).await?;
                overview.reserved = db_jobs_count(true, false, now).await?;
            }
            "rabbitmq" => {
                if let Some(laravel::config::queue::ConnectionConfig::Custom(custom)) =
                    queue_config.connections.get("rabbitmq")
                {
                    let queue_name = custom.queue.clone();
                    overview.default_queue = queue_name.clone();
                    if let Ok(settings) =
                        laravel::config::DriverSettings::downcast::<crate::config::rabbitmq::RabbitMqSettings>(
                            custom.settings.as_ref(),
                            "queue connection `rabbitmq`",
                        )
                    {
                        let driver = crate::queue::rabbitmq_driver::RabbitMqDriver::new(settings.clone());
                        let mut status = "disconnected";
                        let mut error_message: Option<String> = None;
                        match laravel::queue::Driver::sizes(&driver, &queue_name).await {
                            Ok(Some(sizes)) => {
                                overview.pending = sizes.pending as i64;
                                status = "connected";
                            }
                            Ok(None) => {
                                status = "connected";
                            }
                            Err(error) => {
                                error_message = Some(error.to_string());
                            }
                        }
                        let mut details = serde_json::json!({
                            "status": status,
                            "host": settings.host,
                            "port": settings.port,
                            "vhost": settings.vhost,
                            "default_queue": queue_name,
                            "exchange": settings.exchange,
                            "exchange_type": settings.exchange_type,
                        });
                        if let Some(error_message) = error_message {
                            details["error"] = Value::String(error_message);
                        }
                        overview.details = details;
                    }
                }
            }
            _ => {}
        }

        Ok(overview)
    }

    /// Queued jobs of the configured driver, oldest first.
    pub async fn active_jobs(kind: &str, per_page: u64, page: u64) -> laravel::Result<Vec<QueuedJob>> {
        let driver = laravel::config().queue.default.clone();
        let default_queue = "default".to_owned();
        let mut items = Vec::new();

        if driver == "redis" {
            let Ok(mut connection) = laravel::redis::connection("default") else {
                return Ok(items);
            };

            if kind == "all" || kind == "pending" {
                for key in keys_for(&default_queue, "") {
                    let raw: Vec<String> = connection.lrange(key, 0, 99).await.unwrap_or_default();
                    for payload in raw {
                        if let Some(job) = parse_job_payload(&payload, "pending", &default_queue, None) {
                            items.push(job);
                        }
                    }
                }
            }

            if kind == "all" || kind == "scheduled" {
                for key in keys_for(&default_queue, "delayed") {
                    let raw: Vec<(String, f64)> = connection
                        .command::<Vec<(String, f64)>>("ZRANGE")
                        .arg(key)
                        .arg(0)
                        .arg(99)
                        .arg("WITHSCORES")
                        .await
                        .unwrap_or_default();
                    for (payload, score) in raw {
                        if let Some(job) = parse_job_payload(&payload, "scheduled", &default_queue, Some(score as i64)) {
                            items.push(job);
                        }
                    }
                }
            }

            if kind == "all" || kind == "reserved" {
                for key in keys_for(&default_queue, "reserved") {
                    let raw: Vec<(String, f64)> = connection
                        .command::<Vec<(String, f64)>>("ZRANGE")
                        .arg(key)
                        .arg(0)
                        .arg(99)
                        .arg("WITHSCORES")
                        .await
                        .unwrap_or_default();
                    for (payload, score) in raw {
                        if let Some(job) = parse_job_payload(&payload, "reserved", &default_queue, Some(score as i64)) {
                            items.push(job);
                        }
                    }
                }
            }

            return Ok(items);
        }

        if driver == "database" {
            let now = jiff::Timestamp::now().as_second();
            let mut query = laravel::db::table("jobs");
            query = match kind {
                "pending" => query.filter(laravel::db::col("reserved_at").is_null())
                    .filter(laravel::db::col("available_at").le(now)),
                "scheduled" => query.filter(laravel::db::col("available_at").gt(now)),
                "reserved" => query.filter(laravel::db::col("reserved_at").is_not_null()),
                _ => query,
            };

            let rows = query
                .order_by(laravel::db::col("available_at").asc())
                .offset((page.max(1) - 1) * per_page)
                .limit(per_page)
                .get::<JobRow>()
                .await?;

            for row in rows {
                let status = if row.reserved_at.is_some() {
                    "reserved"
                } else if row.available_at > now {
                    "scheduled"
                } else {
                    "pending"
                };
                if let Some(job) = parse_job_payload(&row.payload, status, &row.queue, Some(row.available_at)) {
                    items.push(job);
                }
            }
        }

        Ok(items)
    }

    /// Failed jobs, newest first, optionally filtered by text.
    pub async fn failed_jobs(search: Option<&str>, per_page: u64, page: u64) -> laravel::Result<Vec<FailedJob>> {
        let mut query = laravel::db::table("failed_jobs");
        if let Some(search) = search.filter(|search| !search.is_empty()) {
            let pattern = format!("%{search}%");
            // PHP searches the uuid, queue, payload, and exception columns.
            query = query.filter(
                laravel::db::col("uuid").like(&pattern)
                    | laravel::db::col("queue").like(&pattern)
                    | laravel::db::col("payload").like(&pattern)
                    | laravel::db::col("exception").like(&pattern),
            );
        }

        let rows = query
            .order_by(laravel::db::col("id").desc())
            .offset((page.max(1) - 1) * per_page)
            .limit(per_page)
            .get::<FailedJobRow>()
            .await?;

        Ok(rows
            .into_iter()
            .map(|row| {
                let payload: Value = serde_json::from_str(&row.payload).unwrap_or(Value::Null);
                let display_name = payload
                    .get("displayName")
                    .or_else(|| payload.pointer("/data/commandName"))
                    .and_then(Value::as_str)
                    .unwrap_or("Unknown Job");
                FailedJob {
                    id: row.id.to_string(),
                    uuid: row.uuid,
                    connection: row.connection,
                    queue: row.queue,
                    name: display_name.rsplit('\\').next().unwrap_or(display_name).to_owned(),
                    full_name: display_name.to_owned(),
                    failed_at: row.failed_at.map(crate::support::FormatHelper::format_timestamp),
                    exception_summary: limit(&row.exception, 200),
                    exception_full: row.exception,
                    payload,
                }
            })
            .collect())
    }

    /// Retry one failed job (or every job with `id = "all"`), as
    /// `queue:retry` does: push its payload back to its connection and queue
    /// with the attempts reset, then forget the failed row.
    pub async fn retry_failed_job(id: &str) -> laravel::Result<()> {
        let rows = if id == "all" {
            laravel::db::table("failed_jobs")
                .order_by(laravel::db::col("id").asc())
                .get::<FailedJobRow>()
                .await?
        } else {
            laravel::db::table("failed_jobs")
                .filter(by_id(id))
                .get::<FailedJobRow>()
                .await?
        };

        for row in rows {
            requeue(&row.connection, &row.queue, &row.payload).await?;
            laravel::db::table("failed_jobs")
                .filter(laravel::db::col("id").eq(row.id))
                .delete()
                .await?;
        }

        Ok(())
    }

    /// Delete one failed job.
    ///
    /// PHP's `database-uuids` failer addresses a failed job by its uuid, while
    /// the backoffice lists the numeric id; both are accepted.
    pub async fn forget_failed_job(id: &str) -> laravel::Result<()> {
        laravel::db::table("failed_jobs")
            .filter(by_id(id))
            .delete()
            .await?;

        Ok(())
    }

    /// Delete every failed job.
    pub async fn flush_failed_jobs() -> laravel::Result<u64> {
        laravel::db::table("failed_jobs").delete().await
    }
}

/// A row of the `jobs` table.
#[derive(Debug, Clone, laravel::db::FromRow)]
struct JobRow {
    #[allow(dead_code)]
    id: i64,
    #[allow(dead_code)]
    queue: String,
    payload: String,
    #[allow(dead_code)]
    attempts: i64,
    reserved_at: Option<i64>,
    available_at: i64,
}

/// A row of the `failed_jobs` table.
#[derive(Debug, Clone, laravel::db::FromRow)]
struct FailedJobRow {
    id: i64,
    uuid: String,
    connection: String,
    queue: String,
    payload: String,
    exception: String,
    failed_at: Option<laravel::time::Timestamp>,
}

async fn failed_jobs_count() -> laravel::Result<i64> {
    Ok(laravel::db::table("failed_jobs").count().await? as i64)
}

/// Count jobs: reserved ones, or unreserved ones available at/before `now`
/// (`upcoming = false`) or after it (`upcoming = true`).
async fn db_jobs_count(reserved: bool, upcoming: bool, now: i64) -> laravel::Result<i64> {
    let mut query = laravel::db::table("jobs");
    if reserved {
        query = query.filter(laravel::db::col("reserved_at").is_not_null());
    } else {
        query = query.filter(laravel::db::col("reserved_at").is_null());
        query = if upcoming {
            query.filter(laravel::db::col("available_at").gt(now))
        } else {
            query.filter(laravel::db::col("available_at").le(now))
        };
    }

    Ok(query.count().await? as i64)
}

/// Parse a Laravel job payload, as `parseJobPayload`.
pub fn parse_job_payload(raw: &str, status: &str, queue: &str, score: Option<i64>) -> Option<QueuedJob> {
    let payload: Value = serde_json::from_str(raw).ok()?;
    if !payload.is_object() {
        return None;
    }

    let display_name = payload
        .get("displayName")
        .or_else(|| payload.pointer("/data/commandName"))
        .and_then(Value::as_str)
        .unwrap_or("Unknown Job")
        .to_owned();

    let name = display_name.rsplit('\\').next().unwrap_or(&display_name).to_owned();

    let created_at = payload
        .get("createdAt")
        .and_then(as_i64)
        .and_then(|seconds| jiff::Timestamp::from_second(seconds).ok())
        .map(crate::support::FormatHelper::format_timestamp);
    let scheduled_for = score
        .and_then(|seconds| jiff::Timestamp::from_second(seconds).ok())
        .map(crate::support::FormatHelper::format_timestamp);

    Some(QueuedJob {
        id: payload.get("id").or_else(|| payload.get("uuid")).cloned().unwrap_or_else(|| {
            Value::String(crate::support::FormatHelper::random_string(16))
        }),
        uuid: payload.get("uuid").and_then(Value::as_str).unwrap_or_default().to_owned(),
        name,
        full_name: display_name,
        queue: queue.to_owned(),
        status: status.to_owned(),
        attempts: payload.get("attempts").and_then(as_i64).unwrap_or(0),
        max_tries: payload.get("maxTries").cloned().unwrap_or(Value::Null),
        timeout: payload.get("timeout").cloned().unwrap_or(Value::Null),
        created_at,
        scheduled_for,
        raw_payload: payload,
    })
}

/// A JSON number as an integer.
fn as_i64(value: &Value) -> Option<i64> {
    value.as_i64().or_else(|| value.as_str().and_then(|text| text.parse().ok()))
}

/// `Str::limit($value, $limit)`: the text cut to `limit` characters plus `...`.
fn limit(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        text.to_owned()
    } else {
        format!("{}...", text.chars().take(max).collect::<String>().trim_end())
    }
}

/// Match a failed job by numeric id, or by uuid when the id isn't a number,
/// as PHP's `database-uuids` failer does.
fn by_id(id: &str) -> laravel::db::Condition {
    match id.parse::<i64>() {
        Ok(parsed) => laravel::db::col("id").eq(parsed),
        Err(_) => laravel::db::col("uuid").eq(id),
    }
}

/// Push a failed job's payload back onto its queue, as `queue:retry` does.
///
/// The payload keeps its PHP envelope (a PHP worker may take it) with its
/// attempts reset, so it runs afresh. A payload this app can't read is an
/// error rather than a silent drop: the failed row stays for the operator.
async fn requeue(connection: &str, queue: &str, payload: &str) -> laravel::Result<()> {
    use laravel::config::queue::ConnectionConfig;
    use laravel::queue::Driver as _;

    let mut envelope: Value = serde_json::from_str(payload)
        .map_err(|error| laravel::Error::msg(format!("the failed job's payload isn't JSON: {error}")))?;
    if let Some(object) = envelope.as_object_mut() {
        object.insert(String::from("attempts"), Value::from(0));
    }
    let envelope = envelope.to_string();

    let config = laravel::config()
        .queue
        .connections
        .get(connection)
        .cloned()
        .ok_or_else(|| laravel::Error::msg(format!("queue connection `{connection}` isn't defined")))?;

    match config {
        ConnectionConfig::Redis(redis) => {
            let driver = crate::queue::redis_driver::PhpRedisDriver::new(
                &redis.connection,
                None,
                crate::config::redis::redis_key_prefix(),
            );

            driver.push(queue, envelope, std::time::Duration::ZERO).await
        }
        ConnectionConfig::Database(database) => {
            let now = jiff::Timestamp::now().as_second();
            laravel::db::connection(database.connection.as_deref().unwrap_or("mysql"))?
                .table(database.table.as_str())
                .insert(laravel::db::values! {
                    queue: queue,
                    payload: envelope,
                    attempts: 0_i64,
                    reserved_at: Option::<i64>::None,
                    available_at: now,
                    created_at: now,
                })
                .await
                .map(drop)
        }
        ConnectionConfig::Custom(custom) if custom.driver.eq_ignore_ascii_case("rabbitmq") => {
            let settings = laravel::config::DriverSettings::downcast::<
                crate::config::rabbitmq::RabbitMqSettings,
            >(custom.settings.as_ref(), "queue connection `rabbitmq`")?
            .clone();
            let driver = crate::queue::rabbitmq_driver::RabbitMqDriver::new(settings)
                .connection_name(connection);

            driver.push(queue, envelope, std::time::Duration::ZERO).await
        }
        other => Err(laravel::Error::msg(format!(
            "a failed job on the `{}` connection can't be pushed back",
            other.driver()
        ))),
    }
}

/// Parse Redis `INFO` output into its fields.
///
/// Sections start with `# Name`; each other line is `field:value`.
pub fn parse_info(text: &str) -> std::collections::HashMap<String, String> {
    text.lines()
        .filter(|line| !line.starts_with('#') && !line.trim().is_empty())
        .filter_map(|line| line.split_once(':'))
        .map(|(key, value)| (key.trim().to_owned(), value.trim().to_owned()))
        .collect()
}
