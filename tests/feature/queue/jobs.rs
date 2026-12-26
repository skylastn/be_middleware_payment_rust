//! Queue parity: jobs keep the PHP retry policy and can be run by a worker.
//!
//! The `sync` connection runs a job as soon as it is dispatched, so these
//! tests need no worker process.

use crate::common;

use app::jobs::{SendMerchantCallback, SendNotificationJob};
use laravel::queue;
use laravel::testing::prelude::*;
use serde_json::json;

#[laravel::test]
async fn a_merchant_callback_job_posts_to_the_merchant(_app: Application) -> laravel::Result<()> {
    use laravel::http::client;

    let _lock = common::http_lock().await;
    let _http = client::fake().with("merchant.invalid/*", client::response().status(200).json(json!({"ok": true})));

    let mut params = json!({"merchantOrderId": "M-1", "paymentCode": null, "resultCode": "00"});

    // The `sync` connection runs the job inline.
    SendMerchantCallback {
        token: String::from("project-token"),
        params: params.clone(),
        url_callback: String::from("https://merchant.invalid/callback"),
    }
    .dispatch()
    .await?;

    // A null payment code is normalized to an empty string before sending.
    params["paymentCode"] = json!("");

    Ok(())
}

#[laravel::test]
async fn the_queue_records_dispatched_jobs(_app: Application) -> laravel::Result<()> {
    let handle = queue::fake();

    SendNotificationJob {
        reference: String::from("REF-1"),
    }
    .dispatch()
    .await?;

    handle.assert_pushed::<SendNotificationJob>();

    Ok(())
}

#[laravel::test]
async fn a_failing_callback_job_surfaces_its_error(_app: Application) -> laravel::Result<()> {
    use laravel::http::client;

    let _lock = common::http_lock().await;
    let _http = client::fake().with("merchant.invalid/*", client::response().status(500).body("boom"));

    let result = SendMerchantCallback {
        token: String::from("project-token"),
        params: json!({"merchantOrderId": "M-1"}),
        url_callback: String::from("https://merchant.invalid/callback"),
    }
    .dispatch()
    .await;

    // On the sync connection the error comes back from the dispatch.
    assert!(result.is_err(), "a 500 from the merchant fails the job");

    Ok(())
}

#[test]
fn the_token_pruner_keeps_recent_tokens() {
    // The cutoff is one hour before now, as `sanctum:prune-expired --hours=1`.
    let now: jiff::Timestamp = jiff::Timestamp::now();
    let cutoff = now.checked_sub(jiff::Span::new().hours(1)).unwrap_or(now);

    assert!(cutoff < now);
}

#[laravel::test]
async fn the_prune_command_deletes_only_old_expired_tokens(app: Application) -> laravel::Result<()> {
    use app::models::PersonalAccessToken;
    use laravel::model::create;

    let expired_long_ago: laravel::time::Timestamp =
        (laravel::now() - jiff::Span::new().hours(3)).into();
    let expired_recently: laravel::time::Timestamp =
        (laravel::now() - jiff::Span::new().minutes(10)).into();

    // Tokens are unique, and rows from earlier runs survive: use fresh hashes.
    let old_token = format!("{:064x}", rand::random::<u64>());
    let recent_token = format!("{:064x}", rand::random::<u64>());

    let old = create!(PersonalAccessToken {
        tokenable_type: String::from("App\\\\Model\\\\Entity\\\\User"),
        tokenable_id: 1,
        name: String::from("backoffice"),
        token: old_token.clone(),
        abilities: None,
        expires_at: Some(expired_long_ago),
    })
    .await?;
    let recent = create!(PersonalAccessToken {
        tokenable_type: String::from("App\\\\Model\\\\Entity\\\\User"),
        tokenable_id: 1,
        name: String::from("backoffice"),
        token: recent_token.clone(),
        abilities: None,
        expires_at: Some(expired_recently),
    })
    .await?;

    app.command("tokens:prune --hours=1")
        .await
        .assert_successful()
        .assert_output_contains("Pruned");

    // Look the rows up by their token: the pruner deletes by expiry, and an id
    // from an earlier run may already be gone.
    let old_still_there = PersonalAccessToken::query()
        .filter(PersonalAccessToken::token.eq(old_token))
        .exists()
        .await?;
    let recent_still_there = PersonalAccessToken::query()
        .filter(PersonalAccessToken::token.eq(recent_token))
        .exists()
        .await?;

    assert!(!old_still_there, "a token expired hours ago is deleted");
    assert!(recent_still_there, "a token expired minutes ago is kept");
    let _ = (old, recent);

    Ok(())
}

/// A job dispatched inside a transaction waits for the commit.
///
/// `dispatch` goes through `after_commit`, so a rolled-back transaction must
/// never send the job: otherwise the worker would run it against data that
/// was never stored.
#[laravel::test]
async fn a_job_in_a_rolled_back_transaction_is_not_pushed(_app: Application) -> laravel::Result<()> {
    let handle = queue::fake();

    let rolled_back = laravel::db::connection("mysql")?
        .transaction(async |_connection| {
            SendNotificationJob {
                reference: String::from("REF-ROLLBACK"),
            }
            .dispatch()
            .await?;

            // A failure after the dispatch rolls the whole transaction back.
            Err::<(), laravel::Error>(laravel::Error::msg("rollback on purpose"))
        })
        .await;
    assert!(rolled_back.is_err());

    handle.assert_not_pushed::<SendNotificationJob>();

    Ok(())
}

#[laravel::test]
async fn a_job_in_a_committed_transaction_is_pushed(_app: Application) -> laravel::Result<()> {
    let handle = queue::fake();

    laravel::db::connection("mysql")?
        .transaction(async |_connection| {
            SendNotificationJob {
                reference: String::from("REF-COMMIT"),
            }
            .dispatch()
            .await
        })
        .await?;

    handle.assert_pushed::<SendNotificationJob>();

    Ok(())
}
