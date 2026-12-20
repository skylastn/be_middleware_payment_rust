//! Admin queue monitor endpoints (`/api/admin/queue/*`), admins only.

use app::enums::{AccessResource, UserRole};
use app::models::User;
use laravel::model::create;
use laravel::testing::prelude::*;
use serde_json::json;

async fn admin_token(_app: &Application) -> laravel::Result<String> {
    let email = format!("queue-{}@example.test", app::support::FormatHelper::random_string(8));
    let hash = laravel::hash::make("password").await?;

    let user = create!(User {
        name: String::from("Queue Admin"),
        email: email.clone(),
        email_verified_at: None,
        password: String::from(hash.as_str()),
        role: UserRole::Admin,
        access_role_id: None,
        remember_token: None,
    })
    .await?;

    let (token, _expires_at) = app::services::TokenService::issue_backoffice_token(&user, 60).await?;

    Ok(token)
}

async fn sub_role_token(_app: &Application) -> laravel::Result<String> {
    let role = create!(app::models::AccessRole {
        name: String::from("Limited"),
        key: format!("limited-{}", app::support::FormatHelper::random_string(8)),
        description: None,
        is_active: true,
    })
    .await?;
    create!(app::models::AccessRolePermission {
        access_role_id: role.id,
        resource: AccessResource::Queue,
        scope: app::enums::AccessScope::None,
        can_write: false,
    })
    .await?;

    let email = format!("sub-{}@example.test", app::support::FormatHelper::random_string(8));
    let hash = laravel::hash::make("password").await?;
    let user = create!(User {
        name: String::from("Sub User"),
        email: email,
        email_verified_at: None,
        password: String::from(hash.as_str()),
        role: UserRole::User,
        access_role_id: Some(role.id),
        remember_token: None,
    })
    .await?;

    let (token, _expires_at) = app::services::TokenService::issue_backoffice_token(&user, 60).await?;

    Ok(token)
}

#[laravel::test]
async fn the_overview_needs_a_token(_app: Application) {
    _app.get("/api/admin/queue/overview").await.assert_unauthorized();
}

#[laravel::test]
async fn an_admin_reads_the_overview(_app: Application) -> laravel::Result<()> {
    let token = admin_token(&_app).await?;

    let response = _app
        .get("/api/admin/queue/overview")
        .header("Authorization", format!("Bearer {token}"))
        .await;

    response.assert_ok();
    let body: serde_json::Value = response.json();
    assert_eq!(body["message"], json!("Success Get Queue Overview"));
    assert!(body["data"]["driver"].is_string());
    assert!(body["data"]["stats"]["failed"].is_number());

    Ok(())
}

#[laravel::test]
async fn a_non_admin_is_forbidden(_app: Application) -> laravel::Result<()> {
    let token = sub_role_token(&_app).await?;

    let response = _app
        .get("/api/admin/queue/overview")
        .header("Authorization", format!("Bearer {token}"))
        .await;

    response.assert_forbidden();

    Ok(())
}

#[laravel::test]
async fn failed_jobs_and_their_actions(_app: Application) -> laravel::Result<()> {
    let token = admin_token(&_app).await?;
    let uuid = format!("uuid-{}", app::support::FormatHelper::random_string(12));
    // The search covers uuid, queue, payload and exception; the marker goes
    // into the exception text.
    let marker = format!("marker-{}", app::support::FormatHelper::random_string(12));

    laravel::db::table("failed_jobs")
        .insert(laravel::db::values! {
            "uuid": uuid.clone(),
            "connection": "redis",
            "queue": "default",
            "payload": json!({"displayName": "App\\\\Jobs\\\\SendMerchantCallback"}).to_string(),
            "exception": format!("RuntimeException: boom {marker}"),
        })
        .await?;

    let listed = _app
        .get(format!("/api/admin/queue/failed-jobs?search={marker}"))
        .header("Authorization", format!("Bearer {token}"))
        .await;
    listed.assert_ok();
    let body: serde_json::Value = listed.json();
    let rows = body["data"].as_array().expect("a list of failed jobs");
    let job = rows.iter().find(|row| row["uuid"] == json!(uuid)).expect("the inserted job");
    // PHP's monitor casts the id to a string.
    let id = job["id"].as_str().expect("a string id");

    let deleted = _app
        .delete(format!("/api/admin/queue/failed-jobs/{id}"))
        .header("Authorization", format!("Bearer {token}"))
        .await;
    deleted.assert_ok();

    let remaining = _app
        .get(format!("/api/admin/queue/failed-jobs?search={marker}"))
        .header("Authorization", format!("Bearer {token}"))
        .await;
    let body: serde_json::Value = remaining.json();
    assert!(body["data"].as_array().unwrap_or(&Vec::new()).is_empty());

    Ok(())
}

#[laravel::test]
async fn a_test_job_can_be_dispatched(_app: Application) -> laravel::Result<()> {
    use laravel::queue;

    let token = admin_token(&_app).await?;
    let handle = queue::fake();

    let response = _app
        .post("/api/admin/queue/test-dispatch")
        .header("Authorization", format!("Bearer {token}"))
        .json(json!({"message": "hello from test"}))
        .await;

    response.assert_ok();
    let body: serde_json::Value = response.json();
    assert_eq!(body["data"]["message"], json!("hello from test"));
    assert_eq!(body["data"]["note"], json!("Dispatched immediately"));

    handle.assert_pushed::<app::jobs::TestQueueJob>();

    Ok(())
}
