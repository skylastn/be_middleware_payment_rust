//! Queue monitor parity (`QueueMonitorService`).
//!
//! The payload parser is the heart of the monitor: it reads Laravel's job
//! envelope, whichever process queued it.

use app::services::system::queue_monitor_service::{QueueMonitorService, parse_job_payload};
use laravel::testing::prelude::*;
use serde_json::json;

#[test]
fn a_laravel_payload_is_parsed() {
    let payload = json!({
        "uuid": "uuid-1",
        "displayName": "App\\\\Jobs\\\\SendMerchantCallback",
        "job": "Illuminate\\\\Queue\\\\CallQueuedHandler@call",
        "maxTries": 5,
        "maxExceptions": null,
        "failOnTimeout": false,
        "backoff": 10,
        "timeout": 60,
        "retryUntil": null,
        "data": {"commandName": "App\\\\Jobs\\\\SendMerchantCallback", "command": "..."},
        "attempts": 2,
        "createdAt": 1_700_000_000,
    })
    .to_string();

    let job = parse_job_payload(&payload, "pending", "default", None).expect("a valid payload");

    assert_eq!(job.uuid, "uuid-1");
    assert_eq!(job.name, "SendMerchantCallback", "the short class name");
    assert_eq!(job.full_name, "App\\\\Jobs\\\\SendMerchantCallback");
    assert_eq!(job.status, "pending");
    assert_eq!(job.queue, "default");
    assert_eq!(job.attempts, 2);
    assert_eq!(job.max_tries, json!(5));
    assert_eq!(job.timeout, json!(60));
    assert!(job.created_at.is_some());
    assert!(job.scheduled_for.is_none());
}

#[test]
fn a_delayed_job_keeps_its_schedule() {
    let payload = json!({"uuid": "u-2", "displayName": "App\\\\Jobs\\\\X", "attempts": 0}).to_string();

    let job = parse_job_payload(&payload, "scheduled", "default", Some(1_700_000_100)).expect("valid");

    assert_eq!(job.status, "scheduled");
    assert!(job.scheduled_for.is_some());
}

#[test]
fn a_payload_without_a_name_falls_back_to_the_command_name() {
    let payload = json!({"uuid": "u-3", "data": {"commandName": "App\\\\Jobs\\\\OnlyCommand"}}).to_string();

    let job = parse_job_payload(&payload, "reserved", "high", None).expect("valid");

    assert_eq!(job.name, "OnlyCommand");
    assert_eq!(job.full_name, "App\\\\Jobs\\\\OnlyCommand");
    assert_eq!(job.queue, "high");
    assert_eq!(job.attempts, 0);
}

#[test]
fn an_unknown_job_is_labelled() {
    let payload = json!({"uuid": "u-4"}).to_string();

    let job = parse_job_payload(&payload, "pending", "default", None).expect("valid");

    assert_eq!(job.name, "Unknown Job");
}

#[test]
fn invalid_json_is_skipped() {
    assert!(parse_job_payload("not json", "pending", "default", None).is_none());
    assert!(parse_job_payload("[1, 2]", "pending", "default", None).is_none());
}

#[laravel::test]
async fn the_overview_reports_the_driver(_app: Application) -> laravel::Result<()> {
    let overview = QueueMonitorService::overview().await?;

    // The test environment runs the `sync` driver, so no queue backend is read.
    assert_eq!(overview.driver, "sync");
    assert_eq!(overview.default_queue, "default");
    assert!(!overview.timestamp.is_empty());

    Ok(())
}

#[laravel::test]
async fn failed_jobs_are_listed_and_managed(_app: Application) -> laravel::Result<()> {
    let uuid = format!("uuid-{}", app::support::FormatHelper::random_string(12));
    let payload = json!({
        "displayName": "App\\\\Jobs\\\\SendMerchantCallback",
        "uuid": uuid,
    })
    .to_string();

    laravel::db::table("failed_jobs")
        .insert(laravel::db::values! {
            "uuid": uuid.clone(),
            "connection": "redis",
            "queue": "default",
            "payload": payload,
            "exception": "RuntimeException: merchant timed out",
        })
        .await?;

    let rows = QueueMonitorService::failed_jobs(Some("merchant timed out"), 20, 1).await?;
    assert!(rows.iter().any(|row| row.uuid == uuid));
    let row = rows.iter().find(|row| row.uuid == uuid).expect("the inserted row");
    assert_eq!(row.name, "SendMerchantCallback");
    assert_eq!(row.full_name, "App\\\\Jobs\\\\SendMerchantCallback");
    // The backoffice reads these PHP field names.
    assert_eq!(row.exception_summary, "RuntimeException: merchant timed out");
    assert_eq!(row.exception_full, "RuntimeException: merchant timed out");
    assert_eq!(row.payload["uuid"], json!(uuid));

    // Forget deletes one row; PHP's failer addresses it by uuid too.
    QueueMonitorService::forget_failed_job(&row.uuid).await?;
    let rows = QueueMonitorService::failed_jobs(Some(&uuid), 20, 1).await?;
    assert!(rows.is_empty());

    Ok(())
}

#[test]
fn both_queue_key_layouts_are_read() {
    use app::services::system::queue_monitor_service::{pending_keys, set_keys};

    // Laravel PHP: queues:default. Rust driver: queues:{default} (hash-tagged,
    // so a Redis cluster keeps the list's keys in one slot).
    assert_eq!(
        pending_keys("default"),
        ["queues:default".to_owned(), "queues:{default}".to_owned()]
    );
    assert_eq!(
        set_keys("default", "delayed"),
        ["queues:default:delayed".to_owned(), "queues:{default}:delayed".to_owned()]
    );
}

#[laravel::test]
async fn the_pending_count_sums_both_layouts(_app: Application) -> laravel::Result<()> {
    use app::services::system::queue_monitor_service::pending_count;
    use laravel::redis::Commands;

    let queue = format!("q{}", app::support::FormatHelper::random_string(8));
    let mut connection = laravel::redis::connection("default")?;
    connection.rpush(format!("queues:{queue}"), "php-job").await?;
    connection.rpush(format!("queues:{{{queue}}}"), "rust-job").await?;

    assert_eq!(pending_count(&queue).await, 2, "a job in either layout is counted");

    Ok(())
}

#[test]
fn redis_info_is_parsed_from_its_text() {
    use app::services::system::queue_monitor_service::parse_info;

    // Redis answers INFO with one bulk string, not a map.
    let text = "# Server\r\nredis_version:8.6.1\r\nuptime_in_days:0\r\n\r\n# Memory\r\nused_memory_human:26.84M\r\n";
    let info = parse_info(text);

    assert_eq!(info.get("redis_version").map(String::as_str), Some("8.6.1"));
    assert_eq!(info.get("used_memory_human").map(String::as_str), Some("26.84M"));
    assert!(!info.contains_key("# Server"), "section headers are skipped");
    assert_eq!(info.len(), 3);
}

#[laravel::test]
async fn the_overview_reports_redis_details(_app: Application) -> laravel::Result<()> {
    // Against a real Redis, the details are filled instead of empty.
    let overview = app::services::system::QueueMonitorService::overview().await?;

    if overview.driver == "redis" {
        assert!(overview.details.get("redis_version").is_some(), "{}", overview.details);
        assert!(
            overview.details.get("used_memory_human").and_then(|value| value.as_str()) != Some("0M"),
            "{}",
            overview.details
        );
    }

    Ok(())
}

/// PHP's `database-uuids` failer addresses a failed job by uuid; the backoffice
/// lists numeric ids. Both must work, and an unknown id must delete nothing.
#[laravel::test]
async fn failed_jobs_are_addressed_by_id_or_uuid(_app: Application) -> laravel::Result<()> {
    let mut uuids = Vec::new();
    for _ in 0..2 {
        let uuid = format!("uuid-{}", app::support::FormatHelper::random_string(12));
        laravel::db::table("failed_jobs")
            .insert(laravel::db::values! {
                "uuid": uuid.clone(),
                "connection": "redis",
                "queue": "default",
                "payload": "{}",
                "exception": "RuntimeException: probe",
            })
            .await?;
        uuids.push(uuid);
    }

    QueueMonitorService::forget_failed_job(&uuids[0]).await?;
    let rows = QueueMonitorService::failed_jobs(Some(&uuids[0]), 20, 1).await?;
    assert!(rows.is_empty(), "the uuid-addressed row is gone");

    let rows = QueueMonitorService::failed_jobs(Some(&uuids[1]), 20, 1).await?;
    let row = rows.first().expect("the other row stays");
    QueueMonitorService::forget_failed_job(&row.id).await?;
    assert!(QueueMonitorService::failed_jobs(Some(&uuids[1]), 20, 1).await?.is_empty());

    // A non-numeric id that is not a uuid matches nothing instead of id 0.
    QueueMonitorService::forget_failed_job("not-an-id").await?;

    Ok(())
}

/// The console `queue:*` commands read the PHP `failed_jobs` table
/// (`uuid`/`exception`), not the framework's `job_id`/`error` columns.
#[laravel::test]
async fn the_queue_commands_read_the_php_failed_jobs_table(_app: Application) -> laravel::Result<()> {
    let uuid = format!("cmd-{}", app::support::FormatHelper::random_string(12));
    laravel::db::table("failed_jobs")
        .insert(laravel::db::values! {
            "uuid": uuid.clone(),
            "connection": "redis",
            "queue": "default",
            "payload": "{}",
            "exception": "RuntimeException: command probe",
        })
        .await?;

    // Listed by the monitor the commands use.
    let rows = QueueMonitorService::failed_jobs(Some(&uuid), 20, 1).await?;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].uuid, uuid);

    // Forgotten by uuid, as `queue:forget` does.
    QueueMonitorService::forget_failed_job(&uuid).await?;
    assert!(QueueMonitorService::failed_jobs(Some(&uuid), 20, 1).await?.is_empty());

    Ok(())
}
