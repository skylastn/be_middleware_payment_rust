//! Internal operator endpoints (`/api/other/*`, `/api/test/queue`).

use app::enums::UserRole;
use app::models::User;
use laravel::model::create;
use laravel::testing::prelude::*;
use serde_json::json;

async fn admin_token(_app: &Application) -> laravel::Result<String> {
    let hash = laravel::hash::make("password").await?;
    let user = create!(User {
        name: String::from("Admin"),
        email: format!("tool-{}@example.test", app::support::FormatHelper::random_string(8)),
        email_verified_at: None,
        password: String::from(hash.as_str()),
        role: UserRole::Admin,
        access_role_id: None,
        remember_token: None,
    })
    .await?;
    let (token, _) = app::services::TokenService::issue_backoffice_token(&user, 60).await?;

    Ok(token)
}

#[laravel::test]
async fn the_duitku_signature_is_reproducible(_app: Application) -> laravel::Result<()> {
    let token = admin_token(&_app).await?;

    // The endpoint only answers while APP_DEBUG is on, as the PHP service.
    let response = _app
        .post("/api/other/duitkuEncrpyt")
        .header("Authorization", format!("Bearer {token}"))
        .json(json!({"merchantCode": "D1", "paymentAmount": 1000, "apiKey": "secret"}))
        .await;

    if laravel::config().app.debug {
        response.assert_ok();
        let body: serde_json::Value = response.json();
        assert_eq!(body["message"], json!("Success Create DuitkuEncrpyt"));
        // merchantCode . paymentAmount . dateNow . apiKey
        assert_eq!(
            body["data"]["signature"].as_str().unwrap_or_default().len(),
            64,
            "a SHA-256 hex digest"
        );
    } else {
        response.assert_status(400);
        let body: serde_json::Value = response.json();
        assert_eq!(body["data"], json!("Apps on Production Mode"));
    }

    Ok(())
}

#[laravel::test]
async fn a_test_job_is_dispatched(_app: Application) -> laravel::Result<()> {
    use laravel::queue;

    let token = admin_token(&_app).await?;
    let handle = queue::fake();

    let response = _app
        .post("/api/test/queue")
        .header("Authorization", format!("Bearer {token}"))
        .json(json!({"message": "hello"}))
        .await;

    response.assert_ok();
    let body: serde_json::Value = response.json();
    assert_eq!(body["data"]["dispatched"], json!(true));
    assert_eq!(body["data"]["message"], json!("hello"));

    handle.assert_pushed::<app::jobs::TestQueueJob>();

    Ok(())
}

#[laravel::test]
async fn the_internal_endpoints_need_an_admin(_app: Application) -> laravel::Result<()> {
    let hash = laravel::hash::make("password").await?;
    let user = create!(User {
        name: String::from("Plain"),
        email: format!("plain-{}@example.test", app::support::FormatHelper::random_string(8)),
        email_verified_at: None,
        password: String::from(hash.as_str()),
        role: UserRole::User,
        access_role_id: None,
        remember_token: None,
    })
    .await?;
    let (token, _) = app::services::TokenService::issue_backoffice_token(&user, 60).await?;

    _app.get("/api/test/queue")
        .header("Authorization", format!("Bearer {token}"))
        .await
        .assert_forbidden();

    Ok(())
}

#[laravel::test]
async fn the_duitku_signature_matches_the_php_formula(_app: Application) -> laravel::Result<()> {
    use sha2::{Digest, Sha256};

    // APP_DEBUG comes from the environment; the endpoint only answers when on.
    let token = admin_token(&_app).await?;
    let response = _app
        .post("/api/other/duitkuEncrpyt")
        .header("Authorization", format!("Bearer {token}"))
        .json(json!({
            "merchantCode": "D1",
            "paymentAmount": 1000,
            "apiKey": "secret",
            "type": "callback",
            "merchantOrderId": "INV-1",
        }))
        .await;

    if laravel::config().app.debug {
        response.assert_ok();
        let body: serde_json::Value = response.json();
        // A callback signs merchantCode + amount + order id + api key.
        let expected = hex::encode(Sha256::digest(b"D11000INV-1secret"));
        assert_eq!(body["data"]["signature"], json!(expected));
    } else {
        response.assert_status(400);
    }

    Ok(())
}

/// PHP's `/api/test/queue` accepts `after_commit`: it dispatches inside a DB
/// transaction with ->afterCommit(), and the response says so.
#[laravel::test]
async fn the_test_queue_endpoint_honours_after_commit(_app: Application) -> laravel::Result<()> {
    let token = admin_token(&_app).await?;

    let response = _app
        .post("/api/test/queue")
        .header("Authorization", format!("Bearer {token}"))
        .json(json!({"message": "committed", "after_commit": true}))
        .await;
    response.assert_ok();
    let body: serde_json::Value = response.json();
    assert_eq!(body["data"]["note"], json!("dispatched with afterCommit() inside transaction"));
    assert_eq!(body["data"]["message"], json!("committed"));

    let response = _app
        .post("/api/test/queue")
        .header("Authorization", format!("Bearer {token}"))
        .json(json!({"message": "plain"}))
        .await;
    response.assert_ok();
    assert_eq!(response.json()["data"]["note"], json!("dispatched normally"));

    Ok(())
}
