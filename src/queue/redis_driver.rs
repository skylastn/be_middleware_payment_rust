//! A Redis queue driver that speaks Laravel PHP's key layout and payloads.
//!
//! The PHP app's Redis queue (through the Redis facade) stores each queue as:
//!
//! | Key (`REDIS_PREFIX` + ..) | Type | Holds |
//! | --- | --- | --- |
//! | `queues:{name}` | List | The ready job payloads (JSON) |
//! | `queues:{name}:delayed` | Sorted set | Jobs waiting out a delay, scored by unix time |
//! | `queues:{name}:reserved` | Sorted set | Reserved jobs, scored by the reservation's expiry |
//! | `queues:{name}:notify` | List | One token per ready job, for blocking workers |
//!
//! A payload is Laravel's JSON envelope: `displayName`, `maxTries`, `backoff`,
//! `data.command` (a PHP-serialized job object), `attempts`, and so on. This
//! driver reads and writes that format, so a PHP worker can take a job the
//! Rust app dispatched, and a Rust worker can run a job PHP dispatched.
//!
//! A payload the worker reads has to be laravel-rust's own format. The driver
//! converts on the way in and out: a Rust dispatch becomes a PHP envelope in
//! Redis, and a PHP payload becomes the Rust payload the worker decodes.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use laravel::queue::{ConnectionDefinition, Driver, QueueSizes};
use laravel::redis::Commands as _;
use serde_json::{Value, json};

use super::php_job::PhpJob;
use super::php_redis_job::PhpRedisJob;
use super::php_value::PhpValue;

/// The JSON `job` a PHP payload names for a queued command object.
const PHP_JOB: &str = "Illuminate\\Queue\\CallQueuedHandler@call";

/// Laravel's `retry_after` for the Redis connection in `config/queue.php`.
pub const RETRY_AFTER_SECONDS: u64 = 90;

/// The prefix the Redis facade adds to every key, at the moment the driver is
/// built (a driver may be created before any request context exists).
fn key_prefix(config: &laravel::config::Config) -> String {
    crate::config::redis::redis_key_prefix_from(config)
}

/// One queue's Redis keys, with the PHP prefix applied.
pub(crate) struct Keys {
    base: String,
}

impl Keys {
    pub(crate) fn new(prefix: &str, queue: &str) -> Self {
        Self {
            base: format!("{prefix}queues:{queue}"),
        }
    }

    pub(crate) fn ready(&self) -> String {
        self.base.clone()
    }

    pub(crate) fn delayed(&self) -> String {
        format!("{}:delayed", self.base)
    }

    pub(crate) fn reserved(&self) -> String {
        format!("{}:reserved", self.base)
    }

    pub(crate) fn notify(&self) -> String {
        format!("{}:notify", self.base)
    }
}

pub(crate) fn unix_seconds() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or_default()
}

/// The PHP Redis queue driver.
pub struct PhpRedisDriver {
    connection: String,
    block_for: Option<Duration>,
    prefix: String,
    /// The queue connection's name (`redis`), which PHP stores in
    /// `failed_jobs.connection` and `queue:retry` reads back.
    connection_name: String,
}

impl PhpRedisDriver {
    pub fn new(connection: &str, block_for: Option<Duration>, prefix: String) -> Self {
        Self {
            connection: connection.to_owned(),
            block_for,
            prefix,
            connection_name: String::from("redis"),
        }
    }

    /// Set the queue connection name stored with failed jobs.
    pub fn connection_name(mut self, name: &str) -> Self {
        self.connection_name = name.to_owned();
        self
    }

    pub(crate) fn connection(&self) -> laravel::Result<laravel::redis::Connection> {
        laravel::redis::connection(&self.connection)
    }

    pub(crate) fn keys(&self, queue: &str) -> Keys {
        Keys::new(&self.prefix, queue)
    }

    /// Migrate due delayed and lapsed reserved jobs back onto the ready list,
    /// as PHP's `migrate()` does before each pop.
    async fn migrate(&self, connection: &laravel::redis::Connection, queue: &str) -> laravel::Result<()> {
        let keys = self.keys(queue);
        let now = unix_seconds();

        let _: i64 = connection
            .eval(MIGRATE)
            .key(keys.delayed())
            .key(keys.ready())
            .key(keys.notify())
            .arg(now)
            .arg(-1)
            .await?;
        let _: i64 = connection
            .eval(MIGRATE)
            .key(keys.reserved())
            .key(keys.ready())
            .key(keys.notify())
            .arg(now)
            .arg(-1)
            .await?;

        Ok(())
    }

    async fn pop(
        &self,
        connection: &laravel::redis::Connection,
        queue: &str,
    ) -> laravel::Result<Option<PhpRedisJob>> {
        let keys = self.keys(queue);
        let reserved_at = unix_seconds().saturating_add(RETRY_AFTER_SECONDS as i64);

        // PHP's pop script returns {job, reserved} and always drops one notify
        // token when it took a job.
        let answer: Vec<Option<String>> = connection
            .eval(POP)
            .key(keys.ready())
            .key(keys.reserved())
            .key(keys.notify())
            .arg(reserved_at)
            .await?;
        let mut answer = answer.into_iter();
        let Some(Some(payload)) = answer.next() else {
            return Ok(None);
        };
        let reserved = answer.next().flatten().unwrap_or_else(|| payload.clone());
        let attempts = attempt_count(&payload);

        let (rust_payload, php_payload) = split_payload(payload);

        Ok(Some(PhpRedisJob::new(
            connection.clone(),
            self.connection_name.clone(),
            queue.to_owned(),
            self.prefix.clone(),
            rust_payload,
            php_payload,
            reserved,
            attempts,
        )))
    }

    async fn wait(&self, queue: &str, block_for: Duration) -> laravel::Result<bool> {
        let keys = self.keys(queue);
        let mut blocking = self.connection()?.dedicated().await?;
        let answered: Option<[String; 2]> = tokio::time::timeout(
            block_for + Duration::from_secs(5),
            blocking.blpop(keys.notify(), block_for.as_secs_f64()),
        )
        .await
        .map_err(|_| laravel::Error::msg("Redis didn't answer BLPOP in time"))??;

        Ok(answered.is_some())
    }
}

impl Driver for PhpRedisDriver {
    type Job = PhpRedisJob;

    async fn push(&self, queue: &str, payload: String, delay: Duration) -> laravel::Result<()> {
        let keys = self.keys(queue);
        let connection = self.connection()?;
        let payload = to_php_payload(&payload).unwrap_or(payload);

        if delay.is_zero() {
            let _: () = connection
                .eval(PUSH)
                .key(keys.ready())
                .key(keys.notify())
                .arg(payload)
                .await?;
        } else {
            let available_at = unix_seconds().saturating_add(delay.as_secs() as i64);
            let _: () = connection
                .eval(LATER)
                .key(keys.delayed())
                .arg(available_at)
                .arg(payload)
                .await?;
        }

        Ok(())
    }

    async fn reserve(&self, queues: &[String]) -> laravel::Result<Option<PhpRedisJob>> {
        for queue in queues {
            let connection = self.connection()?;
            self.migrate(&connection, queue).await?;
            if let Some(job) = self.pop(&connection, queue).await? {
                return Ok(Some(job));
            }
            if let Some(block_for) = self.block_for.filter(|block_for| !block_for.is_zero())
                && self.wait(queue, block_for).await?
                && let Some(job) = self.pop(&connection, queue).await?
            {
                return Ok(Some(job));
            }
        }

        Ok(None)
    }

    async fn clear(&self, queue: &str) -> laravel::Result<u64> {
        let keys = self.keys(queue);
        let cleared: u64 = self
            .connection()?
            .eval(CLEAR)
            .key(keys.ready())
            .key(keys.delayed())
            .key(keys.reserved())
            .key(keys.notify())
            .await?;

        Ok(cleared)
    }

    async fn sizes(&self, queue: &str) -> laravel::Result<Option<QueueSizes>> {
        let keys = self.keys(queue);
        let connection = self.connection()?;
        let pending: u64 = connection.command("LLEN").arg(keys.ready()).await?;
        let delayed: u64 = connection.command("ZCARD").arg(keys.delayed()).await?;
        let reserved: u64 = connection.command("ZCARD").arg(keys.reserved()).await?;

        Ok(Some(QueueSizes {
            pending,
            delayed,
            reserved,
            oldest_pending: None,
            approximate: false,
        }))
    }
}

/// The attempt number of a Laravel payload, as PHP's `RedisJob::attempts()`:
/// the stored count plus this run.
pub(crate) fn attempt_count(payload: &str) -> u32 {
    let attempts = serde_json::from_str::<Value>(payload)
        .ok()
        .and_then(|payload| payload.get("attempts").and_then(Value::as_u64))
        .unwrap_or(0);

    u32::try_from(attempts.saturating_add(1)).unwrap_or(u32::MAX)
}

/// PHP's `push` script: append the payload and one notify token.
const PUSH: &str = r"
redis.call('rpush', KEYS[1], ARGV[1])
redis.call('rpush', KEYS[2], 1)
";

/// PHP's `later` script.
const LATER: &str = r"
redis.call('zadd', KEYS[1], ARGV[1], ARGV[2])
";

/// PHP's `pop` script: pop the job, bump its attempts, reserve it, and drop
/// one notify token.
const POP: &str = r"
local job = redis.call('lpop', KEYS[1])
local reserved = false

if job ~= false then
    local decoded = cjson.decode(job)
    if type(decoded) == 'table' and decoded['attempts'] ~= nil then
        decoded['attempts'] = decoded['attempts'] + 1
        reserved = cjson.encode(decoded)
    else
        reserved = job
    end
    redis.call('zadd', KEYS[2], ARGV[1], reserved)
    redis.call('lpop', KEYS[3])
end

return {job, reserved}
";

/// PHP's `migrateExpiredJobs` script.
const MIGRATE: &str = r"
local val = redis.call('zrangebyscore', KEYS[1], '-inf', ARGV[1], 'limit', 0, tonumber(ARGV[2]))
if next(val) ~= nil then
    redis.call('zremrangebyrank', KEYS[1], 0, #val - 1)
    for i = 1, #val, 100 do
        redis.call('rpush', KEYS[2], unpack(val, i, math.min(i + 99, #val)))
        for j = i, math.min(i + 99, #val) do
            redis.call('rpush', KEYS[3], 1)
        end
    end
end
return #val
";

/// PHP's `release` script, returning 1 when the reservation was still held.
pub(crate) const RELEASE: &str = r"
local removed = redis.call('zrem', KEYS[2], ARGV[1])
if removed > 0 then
    redis.call('zadd', KEYS[1], ARGV[2], ARGV[1])
end
return removed
";

/// Re-score a held reservation, returning 1 when it was still held.
pub(crate) const RENEW: &str = r"
if redis.call('zscore', KEYS[1], ARGV[1]) then
    redis.call('zadd', KEYS[1], ARGV[2], ARGV[1])
    return 1
end
return 0
";

/// PHP's `clear` script.
const CLEAR: &str = r"
local size = redis.call('llen', KEYS[1]) + redis.call('zcard', KEYS[2]) + redis.call('zcard', KEYS[3])
redis.call('del', KEYS[1], KEYS[2], KEYS[3], KEYS[4])
return size
";

/// Register the PHP-compatible driver for the `redis` queue connection, so
/// both apps share one queue layout.
pub fn register(registrar: &mut laravel::container::Registrar) {
    registrar.queue().extend("redis", |app, definition: ConnectionDefinition| {
        let config = app.config();
        let prefix = key_prefix(config);
        let (connection, block_for) = match definition.config() {
            laravel::config::queue::ConnectionConfig::Redis(redis) => {
                (redis.connection.clone(), redis.block_for.map(Duration::from))
            }
            _ => (String::from("default"), None),
        };

        let name = definition.name().to_owned();

        async move { Ok(PhpRedisDriver::new(&connection, block_for, prefix).connection_name(&name)) }
    });

    super::rabbitmq_driver::register(registrar);
}

/// Convert a laravel-rust payload to the PHP envelope when its job is one PHP
/// also defines. Any other payload is returned unchanged.
pub fn to_php_payload(payload: &str) -> Option<String> {
    let stored: Value = serde_json::from_str(payload).ok()?;
    let job = stored.get("job").and_then(Value::as_str)?;
    let spec = crate::jobs::php::spec_for_rust_name(job)?;
    let data = stored.get("data").cloned().unwrap_or_else(|| json!({}));
    let options = crate::jobs::php::options(job);
    let id = stored.get("id").and_then(Value::as_str).unwrap_or_default();
    let uuid = id.to_owned();
    let display_name = spec.php_class;

    let command = crate::jobs::php::php_command(spec.php_class, &data);
    let backoff = options
        .backoff
        .iter()
        .map(|delay| delay.as_secs().to_string())
        .collect::<Vec<_>>()
        .join(",");

    Some(
        json!({
            "uuid": uuid,
            "displayName": display_name,
            "job": PHP_JOB,
            "maxTries": options.tries,
            "maxExceptions": Value::Null,
            "failOnTimeout": false,
            "countCrashesAsExceptions": false,
            "backoff": if backoff.is_empty() { Value::Null } else { Value::String(backoff) },
            "timeout": Value::Null,
            "retryUntil": Value::Null,
            "deleteWhenMissingModels": false,
            "data": {
                "commandName": spec.php_class,
                "command": command,
                "batchId": Value::Null,
            },
            "createdAt": stored.get("dispatched_at").and_then(Value::as_i64).unwrap_or_else(unix_seconds),
            "attempts": 0,
            "id": crate::support::FormatHelper::random_string(32),
            "delay": Value::Null,
        })
        .to_string(),
    )
}

/// Split a payload from Redis into (the payload the worker decodes, the PHP
/// envelope for `failed_jobs`). A laravel-rust payload passes through as-is.
pub(crate) fn split_payload(payload: String) -> (String, String) {
    match to_rust_payload(&payload) {
        Some((rust, php)) => (rust, php),
        None => (payload.clone(), payload),
    }
}

/// Convert a Laravel PHP payload to the laravel-rust payload the worker reads.
///
/// The job's constructor arguments become the payload's `data` under their
/// Rust field names, and the job becomes its registered Rust name. Returns
/// `None` for a payload the app has no Rust job for.
pub fn to_rust_payload(payload: &str) -> Option<(String, String)> {
    let php = php_job(payload)?;
    let job = crate::jobs::php::registered_name_for_php(&php.class)?;

    let stored: Value = serde_json::from_str(payload).ok()?;
    // Keep the payload's Laravel uuid, so a retry reads as the same job.
    let id = stored
        .get("uuid")
        .and_then(Value::as_str)
        .filter(|id| id.parse::<laravel::queue::JobId>().is_ok())
        .map(str::to_owned)
        .unwrap_or_else(|| laravel::str::uuid7().to_string());
    let data = crate::jobs::php::rust_data(&php.class, &php.data);
    let dispatched_at = stored
        .get("createdAt")
        .and_then(Value::as_i64)
        .unwrap_or_else(unix_seconds);

    let rust = json!({
        "version": 1,
        "id": id,
        "job": job,
        "data": data,
        "dispatched_at": dispatched_at,
    })
    .to_string();

    Some((rust, payload.to_owned()))
}

/// Read a PHP payload's job class and its constructor arguments as JSON.
///
/// Returns `None` when the payload isn't Laravel's PHP format.
pub fn php_job(payload: &str) -> Option<PhpJob> {
    let payload: Value = serde_json::from_str(payload).ok()?;
    if payload.get("job").and_then(Value::as_str) != Some(PHP_JOB) {
        return None;
    }
    let command = payload.pointer("/data/command").and_then(Value::as_str)?;
    let command = PhpValue::parse(command).ok()?;
    let PhpValue::Object { class, properties } = command else {
        return None;
    };

    let data = properties
        .iter()
        .map(|(key, value)| (key.clone(), value.to_json()))
        .collect::<serde_json::Map<_, _>>();

    Some(PhpJob {
        class,
        command_name: payload
            .pointer("/data/commandName")
            .and_then(Value::as_str)
            .map(str::to_owned),
        data: Value::Object(data),
        attempts: payload.get("attempts").and_then(Value::as_u64).unwrap_or(0) as u32,
        id: payload
            .get("id")
            .or_else(|| payload.get("uuid"))
            .and_then(Value::as_str)
            .map(str::to_owned),
    })
}

/// Read a PHP array argument as JSON, keeping string keys.
pub fn php_array_to_json(value: &PhpValue) -> Value {
    value.to_json()
}

/// Build the Laravel job envelope for a Rust job payload's fields.
///
/// This is the lower-level helper behind [`to_php_payload`]; tests use it to
/// compare the envelope with what PHP produces.
pub fn php_payload(
    display_name: &str,
    command_class: Option<&str>,
    data: &Value,
    tries: Option<u32>,
    backoff: &[Duration],
    id: &str,
) -> Value {
    let command = command_class.map(|class| crate::jobs::php::php_command(class, data));
    let backoff = backoff
        .iter()
        .map(|delay| delay.as_secs().to_string())
        .collect::<Vec<_>>()
        .join(",");

    json!({
        "uuid": id,
        "displayName": display_name,
        "job": PHP_JOB,
        "maxTries": tries,
        "maxExceptions": Value::Null,
        "failOnTimeout": false,
        "countCrashesAsExceptions": false,
        "backoff": if backoff.is_empty() { Value::Null } else { Value::String(backoff) },
        "timeout": Value::Null,
        "retryUntil": Value::Null,
        "deleteWhenMissingModels": false,
        "data": {
            "commandName": command_class,
            "command": command,
            "batchId": Value::Null,
        },
        "createdAt": unix_seconds(),
        "attempts": 0,
        "id": crate::support::FormatHelper::random_string(32),
        "delay": Value::Null,
    })
}
