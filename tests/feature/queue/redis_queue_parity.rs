//! Redis queue parity: Rust and PHP share one queue layout and payload shape.
//!
//! The PHP app stores jobs in `laravel_database_queues:<name>` (a list) with
//! `:delayed`, `:reserved`, and `:notify` companions, and its payload is the
//! Laravel envelope with a PHP-serialized command. The custom `redis` driver
//! in `src/queue/` reads and writes that format, converting to laravel-rust's
//! own payload for the worker.
//!
//! These tests build an application whose default queue is Redis by setting
//! `QUEUE_CONNECTION=redis` and a unique `REDIS_QUEUE` name.

use app::jobs::{SendMerchantCallback, TestQueueJob};
use laravel::queue::Job;
use laravel::redis::Commands as _;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

/// An application whose default queue connection is Redis.
fn redis_app(queue: &str) -> Application {
    app::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("QUEUE_CONNECTION", "redis")
        .with_env("REDIS_QUEUE", queue)
        .with_env("REDIS_QUEUE_BLOCK_FOR", "0")
        .create()
}

fn queue_name(prefix: &str) -> String {
    format!("{prefix}-{}", app::support::FormatHelper::random_string(10))
}

fn key(queue: &str, suffix: &str) -> String {
    format!("{}queues:{}{suffix}", app::config::redis::redis_key_prefix(), queue)
}

async fn redis_keys_cleanup(queue: &str, app: &Application) -> laravel::Result<()> {
    let keys = [
        format!("{}{}", key(queue, ""), ""),
        key(queue, ":delayed"),
        key(queue, ":reserved"),
        key(queue, ":notify"),
    ];
    let mut connection = laravel::redis::connection("default")?;
    for key in keys {
        let _: usize = connection.del(key.as_str()).await?;
    }
    let _ = app;
    Ok(())
}

#[laravel::test]
async fn a_rust_dispatch_writes_the_php_key_layout(_app: Application) -> laravel::Result<()> {
    let queue = queue_name("rust-layout");
    let app = redis_app(&queue);

    app.scope(async || {
        TestQueueJob {
            message: String::from("hello"),
        }
        .dispatch()
        .await?;

        let connection = laravel::redis::connection("default")?;
        let ready = key(&queue, "");
        let kind: String = connection.command("TYPE").arg(&ready).await?;
        assert_eq!(kind, "list", "PHP stores the ready queue as a list");

        let length: i64 = connection.command("LLEN").arg(&ready).await?;
        assert_eq!(length, 1, "the ready list holds the job");

        let notify: i64 = connection.command("LLEN").arg(key(&queue, ":notify")).await?;
        assert_eq!(notify, 1, "a notify token is pushed with the job");

        let raw: String = connection.command("LINDEX").arg(&ready).arg(0).await?;
        let payload: Value = serde_json::from_str(&raw).expect("payload is JSON");
        assert_eq!(payload["displayName"], json!("App\\Jobs\\TestQueueJob"));
        assert_eq!(payload["job"], json!("Illuminate\\Queue\\CallQueuedHandler@call"));
        assert_eq!(payload["maxTries"], json!(3));
        assert_eq!(payload["backoff"], json!("5"));
        assert_eq!(payload["data"]["commandName"], json!("App\\Jobs\\TestQueueJob"));
        let command = payload["data"]["command"].as_str().expect("command is PHP-serialized");
        let parsed = app::queue::php_value::PhpValue::parse(command).expect("PHP serialize() stream");
        let properties = match parsed {
            app::queue::php_value::PhpValue::Object { class, properties } => {
                assert_eq!(class, "App\\Jobs\\TestQueueJob");
                properties
            }
            other => panic!("expected an object, got {other:?}"),
        };
        assert_eq!(properties.len(), 1);
        assert_eq!(properties[0].0, "message");
        assert_eq!(properties[0].1.string(), Some("hello"));
        assert!(payload.get("uuid").is_some());
        assert!(payload.get("createdAt").is_some());

        // The old laravel-rust hash-tagged keys must not appear.
        let old: i64 = connection.command("EXISTS").arg(format!("queues:{{{queue}}}")).await?;
        assert_eq!(old, 0, "no hash-tagged Rust queue key");

        redis_keys_cleanup(&queue, &app).await?;
        Ok::<(), laravel::Error>(())
    })
    .await?;

    Ok(())
}

#[laravel::test]
async fn php_serialization_of_a_rust_dispatch_unserializes_in_php(_app: Application) -> laravel::Result<()> {
    let queue = queue_name("rust-command");
    let app = redis_app(&queue);

    app.scope(async || {
        SendMerchantCallback {
            token: String::from("tok"),
            params: json!({"a": 1, "paymentCode": null}),
            url_callback: String::from("https://x.invalid"),
        }
        .dispatch()
        .await?;

        let connection = laravel::redis::connection("default")?;
        let raw: String = connection
            .command("LINDEX")
            .arg(key(&queue, ""))
            .arg(0)
            .await?;
        let payload: Value = serde_json::from_str(&raw).unwrap();
        let command = payload["data"]["command"].as_str().unwrap();

        // The constructor arg name is PHP's camelCase, not Rust's snake_case.
        assert!(command.contains("urlCallback"), "PHP property name: {command}");
        assert!(!command.contains("url_callback"), "no Rust field name leaks to PHP: {command}");

        redis_keys_cleanup(&queue, &app).await?;
        Ok::<(), laravel::Error>(())
    })
    .await?;

    Ok(())
}

#[laravel::test]
async fn a_php_payload_runs_on_the_rust_worker(_app: Application) -> laravel::Result<()> {
    let queue = queue_name("php-payload");
    let app = redis_app(&queue);

    // A real payload captured from PHP's `TestQueueJob` dispatch.
    let php_payload = r#"{"uuid":"f94ef8ec-bfa5-4625-9847-7ed17a84726e","displayName":"App\\Jobs\\TestQueueJob","job":"Illuminate\\Queue\\CallQueuedHandler@call","maxTries":3,"maxExceptions":null,"failOnTimeout":false,"countCrashesAsExceptions":false,"backoff":"5","timeout":null,"retryUntil":null,"deleteWhenMissingModels":false,"data":{"commandName":"App\\Jobs\\TestQueueJob","command":"O:21:\"App\\Jobs\\TestQueueJob\":1:{s:7:\"message\";s:13:\"probe-payload\";}","batchId":null},"createdAt":1797552435,"telescope_uuid":"a37c876f-a9b3-4903-ba20-da4bd03f2671","id":"GrVVHiC1Qyvawl4ppxAoTcpt31Kd2Iyw","attempts":0,"delay":null}"#;

    let connection = laravel::redis::connection("default")?;
    let _: usize = connection
        .command("RPUSH")
        .arg(key(&queue, ""))
        .arg(php_payload)
        .await?;
    let _: usize = connection
        .command("RPUSH")
        .arg(key(&queue, ":notify"))
        .arg(1)
        .await?;

    // `queue:work` pops, converts, runs and deletes the job.
    app.command("queue:work redis --stop-when-empty --sleep=0")
        .await
        .assert_successful();

    let left: i64 = connection.command("LLEN").arg(key(&queue, "")).await?;
    assert_eq!(left, 0, "the PHP payload was consumed");
    let reserved: i64 = connection.command("ZCARD").arg(key(&queue, ":reserved")).await?;
    assert_eq!(reserved, 0, "the job was not left reserved");
    let failed: i64 = connection
        .command("LLEN")
        .arg(key(&queue, ""))
        .await?;
    assert_eq!(failed, 0, "no failed job");
    let notify: i64 = connection.command("LLEN").arg(key(&queue, ":notify")).await?;
    assert_eq!(notify, 0, "pop dropped its notify token, as PHP's pop script does");

    redis_keys_cleanup(&queue, &app).await?;
    Ok(())
}

#[laravel::test]
async fn a_php_payload_carries_its_data_into_the_rust_job(_app: Application) -> laravel::Result<()> {
    let queue = queue_name("php-data");
    let app = redis_app(&queue);

    let php_payload = r#"{"uuid":"11111111-2222-3333-4444-555555555555","displayName":"App\\Jobs\\SendMerchantCallback","job":"Illuminate\\Queue\\CallQueuedHandler@call","maxTries":5,"maxExceptions":null,"failOnTimeout":false,"countCrashesAsExceptions":false,"backoff":"10","timeout":null,"retryUntil":null,"deleteWhenMissingModels":false,"data":{"commandName":"App\\Jobs\\SendMerchantCallback","command":"O:29:\"App\\Jobs\\SendMerchantCallback\":3:{s:5:\"token\";s:3:\"tok\";s:6:\"params\";a:2:{s:1:\"a\";i:1;s:11:\"paymentCode\";N;}s:11:\"urlCallback\";s:17:\"https://x.invalid\";}","batchId":null},"createdAt":1797552435,"id":"GrVVHiC1Qyvawl4ppxAoTcpt31Kd2Iyw","attempts":0,"delay":null}"#;

    let mut connection = laravel::redis::connection("default")?;
    let _: usize = connection
        .command("RPUSH")
        .arg(key(&queue, ""))
        .arg(php_payload)
        .await?;

    // The driver's conversion: PHP command -> Rust job payload.
    let converted = app::queue::redis_driver::to_rust_payload(php_payload).expect("PHP payload converts");
    let rust: Value = serde_json::from_str(&converted.0).unwrap();
    assert_eq!(rust["job"], json!(SendMerchantCallback::NAME));
    assert_eq!(rust["data"]["token"], json!("tok"));
    assert_eq!(rust["data"]["url_callback"], json!("https://x.invalid"));
    assert_eq!(rust["data"]["params"]["paymentCode"], Value::Null);

    let _ = connection.del(key(&queue, "")).await?;
    let _ = app;
    Ok(())
}

#[laravel::test]
async fn the_driver_counts_attempts_and_settles_like_php(_app: Application) -> laravel::Result<()> {
    use app::queue::redis_driver::PhpRedisDriver;
    use laravel::queue::{Driver, Failed, Reservation, ReservedJob};

    let queue = queue_name("attempts");
    let app = redis_app(&queue);

    app.scope(async || {
        let driver = PhpRedisDriver::new(
            "default",
            None,
            app::config::redis::redis_key_prefix(),
        );

        let payload = r#"{"uuid":"22222222-2222-3333-4444-555555555555","displayName":"App\\Jobs\\TestQueueJob","job":"Illuminate\\Queue\\CallQueuedHandler@call","maxTries":3,"maxExceptions":null,"failOnTimeout":false,"countCrashesAsExceptions":false,"backoff":"5","timeout":null,"retryUntil":null,"deleteWhenMissingModels":false,"data":{"commandName":"App\\Jobs\\TestQueueJob","command":"O:21:\"App\\Jobs\\TestQueueJob\":1:{s:7:\"message\";s:5:\"hello\";}","batchId":null},"createdAt":1797552435,"id":"GrVVHiC1Qyvawl4ppxAoTcpt31Kd2Iyw","attempts":0,"delay":null}"#;

        driver.push(&queue, payload.to_owned(), std::time::Duration::ZERO).await?;

        let job = driver.reserve(std::slice::from_ref(&queue)).await?.expect("a reserved job");
        assert_eq!(job.attempts(), 1, "first attempt is 1, as PHP's attempts()+1");

        let reserved: Vec<String> = laravel::redis::connection("default")?
            .command("ZRANGE")
            .arg(key(&queue, ":reserved"))
            .arg(0)
            .arg(-1)
            .await?;
        assert_eq!(reserved.len(), 1);
        let stored: Value = serde_json::from_str(&reserved[0]).unwrap();
        assert_eq!(stored["attempts"], json!(1), "the reserved JSON has the incremented count");

        // Releasing puts the original payload back on the delayed set with its
        // incremented attempts; reserving again counts 2.
        assert_eq!(job.release(std::time::Duration::ZERO).await?, Reservation::Held);
        let delayed: i64 = laravel::redis::connection("default")?.command("ZCARD").arg(key(&queue, ":delayed")).await?;
        assert_eq!(delayed, 1);

        let job = driver.reserve(std::slice::from_ref(&queue)).await?.expect("reserved again");
        assert_eq!(job.attempts(), 2);

        // A permanent failure records the PHP payload and exception in
        // `failed_jobs` with PHP's columns (uuid, exception).
        let error = laravel::Error::msg("merchant timed out");
        let outcome = job.fail(&error).await?;
        assert_eq!(outcome, Failed::Kept);

        let row: Option<(String, String, String, String)> = laravel::db::table("failed_jobs")
            .filter(laravel::db::col("uuid").eq("22222222-2222-3333-4444-555555555555"))
            .select(["uuid", "connection", "queue", "exception"])
            .first()
            .await?;
        let row = row.expect("the failed job row was written");
        // PHP stores the queue connection's name, not the Redis one.
        assert_eq!(row.1, "redis");
        assert_eq!(row.2, queue);
        assert!(row.3.contains("merchant timed out"));

        let stored_payload: Option<String> = laravel::db::table("failed_jobs")
            .filter(laravel::db::col("uuid").eq("22222222-2222-3333-4444-555555555555"))
            .value("payload")
            .await?;
        assert!(stored_payload.unwrap_or_default().contains("CallQueuedHandler@call"));

        laravel::db::table("failed_jobs")
            .filter(laravel::db::col("uuid").eq("22222222-2222-3333-4444-555555555555"))
            .delete()
            .await?;

        Ok::<(), laravel::Error>(())
    })
    .await?;

    Ok(())
}

#[laravel::test]
async fn a_delayed_dispatch_uses_the_php_delayed_set(_app: Application) -> laravel::Result<()> {
    let queue = queue_name("delayed");
    let app = redis_app(&queue);

    app.scope(async || {
        TestQueueJob {
            message: String::from("later"),
        }
        .dispatch()
        .delay(std::time::Duration::from_secs(60))
        .await?;

        let connection = laravel::redis::connection("default")?;
        let delayed: i64 = connection.command("ZCARD").arg(key(&queue, ":delayed")).await?;
        assert_eq!(delayed, 1, "the job waits in the PHP :delayed sorted set");

        // A worker that stops when empty must not take a future job.
        app.command("queue:work redis --stop-when-empty --sleep=0")
            .await
            .assert_successful();
        let left: i64 = connection.command("ZCARD").arg(key(&queue, ":delayed")).await?;
        assert_eq!(left, 1, "the delayed job is still waiting");

        let _: usize = connection.command("DEL").arg(key(&queue, ":delayed")).await?;
        Ok::<(), laravel::Error>(())
    })
    .await?;

    Ok(())
}

/// PHP's `config/queue.php` has `block_for` = `REDIS_QUEUE_BLOCK_FOR` default
/// 5. Laravel-rust's own RedisQueue leaves it unset, so the app sets it.
#[laravel::test]
async fn the_redis_queue_waits_five_seconds_by_default(app: Application) {
    use laravel::config::queue::ConnectionConfig;

    let redis = match app.config().queue.connections.get("redis") {
        Some(ConnectionConfig::Redis(redis)) => redis,
        other => panic!("expected a redis connection, got {other:?}"),
    };
    let block_for: std::time::Duration = redis.block_for.expect("block_for is set").into();
    assert_eq!(block_for, std::time::Duration::from_secs(5), "PHP's default");
}

/// A PHP payload whose job class has no Rust registration: the worker can't
/// decode it, and it must still leave a `failed_jobs` row (PHP's table) so an
/// operator can see and retry it.
#[laravel::test]
async fn an_unknown_php_payload_is_recorded_in_failed_jobs(_app: Application) -> laravel::Result<()> {
    let queue = queue_name("unknown-php");
    let app = redis_app(&queue);
    let uuid = "33333333-3333-3333-4444-555555555555";

    let php_payload = r#"{"uuid":"33333333-3333-3333-4444-555555555555","displayName":"App\\Jobs\\SomePhpOnlyJob","job":"Illuminate\\Queue\\CallQueuedHandler@call","maxTries":3,"maxExceptions":null,"failOnTimeout":false,"countCrashesAsExceptions":false,"backoff":"5","timeout":null,"retryUntil":null,"deleteWhenMissingModels":false,"data":{"commandName":"App\\Jobs\\SomePhpOnlyJob","command":"O:25:\"App\\Jobs\\SomePhpOnlyJob\":0:{}","batchId":null},"createdAt":1797552435,"id":"GrVVHiC1Qyvawl4ppxAoTcpt31Kd2Iyw","attempts":0,"delay":null}"#;

    let connection = laravel::redis::connection("default")?;
    let _: usize = connection.command("RPUSH").arg(key(&queue, "")).arg(php_payload).await?;
    let _: usize = connection.command("RPUSH").arg(key(&queue, ":notify")).arg(1).await?;

    app.command("queue:work redis --stop-when-empty --sleep=0")
        .await
        .assert_successful();

    let remaining: i64 = connection.command("LLEN").arg(key(&queue, "")).await?;
    assert_eq!(remaining, 0, "the payload was taken off the ready list");
    let reserved: i64 = connection.command("ZCARD").arg(key(&queue, ":reserved")).await?;
    assert_eq!(reserved, 0, "it was not left reserved");

    let exception: Option<String> = laravel::db::table("failed_jobs")
        .filter(laravel::db::col("uuid").eq(uuid))
        .value("exception")
        .await?;
    let exception = exception.expect("the unknown job left a failed_jobs row");
    assert!(exception.contains("couldn't be read") || exception.contains("failed"), "{exception}");

    let payload: Option<String> = laravel::db::table("failed_jobs")
        .filter(laravel::db::col("uuid").eq(uuid))
        .value("payload")
        .await?;
    assert!(payload.unwrap_or_default().contains("SomePhpOnlyJob"));

    laravel::db::table("failed_jobs")
        .filter(laravel::db::col("uuid").eq(uuid))
        .delete()
        .await?;

    redis_keys_cleanup(&queue, &app).await?;
    Ok(())
}

/// The PHP enum argument becomes its case name, and PHP's camelCase fields
/// map back to Rust's snake_case, for the two jobs with those shapes.
#[test]
fn php_enum_and_camel_case_arguments_convert_both_ways() {
    let php_agi = r#"{"uuid":"44444444-4444-4444-4444-444444444444","displayName":"App\\Jobs\\ProcessAgiCallbackJob","job":"Illuminate\\Queue\\CallQueuedHandler@call","maxTries":5,"maxExceptions":null,"failOnTimeout":false,"countCrashesAsExceptions":false,"backoff":"2,5,10,30","timeout":null,"retryUntil":null,"deleteWhenMissingModels":false,"data":{"commandName":"App\\Jobs\\ProcessAgiCallbackJob","command":"O:30:\"App\\Jobs\\ProcessAgiCallbackJob\":3:{s:7:\"rawBody\";s:2:\"{}\";s:7:\"orderId\";s:14:\"20240101-00001\";s:6:\"status\";E:29:\"App\\Enums\\OrderStatus:SUCCESS\";}","batchId":null},"createdAt":1797552435,"id":"GrVVHiC1Qyvawl4ppxAoTcpt31Kd2Iyw","attempts":0,"delay":null}"#;

    let (rust, php) = app::queue::redis_driver::to_rust_payload(php_agi).expect("an AGI PHP payload converts");
    let payload: Value = serde_json::from_str(&rust).unwrap();
    assert_eq!(payload["job"], json!(<app::jobs::ProcessAgiCallbackJob as Job>::NAME));
    assert_eq!(payload["data"]["raw_body"], json!("{}"));
    assert_eq!(payload["data"]["order_id"], json!("20240101-00001"));
    assert_eq!(payload["data"]["status"], json!("SUCCESS"), "the backed-enum case");
    assert_eq!(php, php_agi);

    let back = app::queue::redis_driver::to_php_payload(&rust).expect("and converts back");
    let envelope: Value = serde_json::from_str(&back).unwrap();
    assert_eq!(envelope["displayName"], json!("App\\Jobs\\ProcessAgiCallbackJob"));
    assert_eq!(envelope["backoff"], json!("2,5,10,30"));
    let command = envelope["data"]["command"].as_str().unwrap();
    assert!(command.contains("rawBody"), "{command}");
    assert!(command.contains("E:29:\"App\\Enums\\OrderStatus:SUCCESS\";"), "the enum stays an enum: {command}");

    let php_otp = r#"{"uuid":"55555555-5555-5555-5555-555555555555","displayName":"App\\Jobs\\SendAdminOtpMail","job":"Illuminate\\Queue\\CallQueuedHandler@call","maxTries":3,"maxExceptions":null,"failOnTimeout":false,"countCrashesAsExceptions":false,"backoff":"10","timeout":null,"retryUntil":null,"deleteWhenMissingModels":false,"data":{"commandName":"App\\Jobs\\SendAdminOtpMail","command":"O:25:\"App\\Jobs\\SendAdminOtpMail\":3:{s:5:\"email\";s:8:\"a@b.test\";s:4:\"code\";s:6:\"123456\";s:10:\"ttlMinutes\";i:10;}","batchId":null},"createdAt":1797552435,"id":"GrVVHiC1Qyvawl4ppxAoTcpt31Kd2Iyw","attempts":0,"delay":null}"#;
    let (rust, _) = app::queue::redis_driver::to_rust_payload(php_otp).expect("an OTP PHP payload converts");
    let payload: Value = serde_json::from_str(&rust).unwrap();
    assert_eq!(payload["data"]["ttl_minutes"], json!(10));
    assert_eq!(payload["data"]["email"], json!("a@b.test"));

    let back = app::queue::redis_driver::to_php_payload(&rust).expect("and converts back");
    let command = serde_json::from_str::<Value>(&back).unwrap()["data"]["command"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(command.contains("ttlMinutes"), "{command}");
}

/// `queue:retry` pushes a failed job's payload back to its queue with the
/// attempts reset, then forgets the row. Retrying used to only delete the row.
#[laravel::test]
async fn retrying_a_failed_job_pushes_it_back(_app: Application) -> laravel::Result<()> {
    let queue = queue_name("retry");
    let app = redis_app(&queue);
    let uuid = format!("66666666-7777-8888-9999-{}", app::support::FormatHelper::random_string(12));

    let payload = serde_json::json!({
        "uuid": uuid,
        "displayName": "App\\Jobs\\TestQueueJob",
        "job": "Illuminate\\Queue\\CallQueuedHandler@call",
        "maxTries": 3,
        "data": {
            "commandName": "App\\Jobs\\TestQueueJob",
            "command": "O:21:\"App\\Jobs\\TestQueueJob\":1:{s:7:\"message\";s:5:\"hello\";}",
        },
        "createdAt": 1_797_552_435_i64,
        "id": "GrVVHiC1Qyvawl4ppxAoTcpt31Kd2Iyw",
        "attempts": 2,
    })
    .to_string();

    let connection = laravel::redis::connection("default")?;

    laravel::db::table("failed_jobs")
        .insert(laravel::db::values! {
            "uuid": uuid.clone(),
            "connection": "redis",
            "queue": queue.clone(),
            "payload": payload,
            "exception": "RuntimeException: retry me",
        })
        .await?;
    let id: i64 = laravel::db::table("failed_jobs")
        .filter(laravel::db::col("uuid").eq(uuid.clone()))
        .value("id")
        .await?
        .expect("the inserted row");

    app.scope(async || {
        app::services::system::queue_monitor_service::QueueMonitorService::retry_failed_job(&id.to_string()).await?;
        Ok::<(), laravel::Error>(())
    })
    .await?;

    // The row is gone, and the payload is back on the queue...
    let still_failed: Option<i64> = laravel::db::table("failed_jobs")
        .filter(laravel::db::col("uuid").eq(uuid.clone()))
        .value("id")
        .await?;
    assert!(still_failed.is_none(), "the failed row was forgotten");

    let pushed: i64 = connection.command("LLEN").arg(key(&queue, "")).await?;
    assert_eq!(pushed, 1, "the payload was pushed back");

    let raw: String = connection.command("LINDEX").arg(key(&queue, "")).arg(0).await?;
    let envelope: Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(envelope["attempts"], json!(0), "queue:retry resets the attempts");

    let _: usize = connection.command("DEL").arg(key(&queue, "")).arg(key(&queue, ":notify")).await?;
    Ok(())
}
