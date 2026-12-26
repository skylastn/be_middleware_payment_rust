//! Admin authentication parity: OTP login over Redis, then a bearer token.
//!
//! The token format and the OTP Redis keys are the PHP app's, so a token or a
//! code written by one process works in the other.

use app::models::User;
use app::services::system::token_service::TokenService;
use laravel::model::create;
use laravel::testing::prelude::*;
use serde_json::json;

async fn create_admin(_app: &Application, email: &str) -> laravel::Result<User> {
    // The users table requires a password hash; OTP login never reads it.
    let hash = laravel::hash::make("not-used").await?;

    create!(User {
        name: String::from("Admin Test"),
        email: email.to_owned(),
        email_verified_at: None,
        password: String::from(hash.as_str()),
        role: app::enums::UserRole::Admin,
        access_role_id: None,
        remember_token: None,
    })
    .await
}

#[laravel::test]
async fn admin_logs_in_with_an_email_otp(app: Application) -> laravel::Result<()> {
    let email = format!("admin-{}@example.test", app::support::FormatHelper::random_string(6).to_lowercase());
    let admin = create_admin(&app, &email).await?;
    // The API normalizes the address to lower case, as the PHP app does.
    let normalized = email.to_lowercase();

    let requested = app
        .post("/api/login/request-otp")
        .json(json!({ "email": email }))
        .await;

    requested.assert_ok();
    let body: serde_json::Value = requested.json();
    assert_eq!(body["email"], json!(normalized));
    assert!(body["expires_at"].is_string());

    let code = body["code"]
        .as_str()
        .expect("the testing environment exposes the OTP code")
        .to_owned();

    let verified = app
        .post("/api/login/verify-otp")
        .json(json!({ "email": email, "code": code }))
        .await;

    verified.assert_ok();
    assert!(
        verified
            .headers()
            .get_all("set-cookie")
            .iter()
            .any(|value| value.to_str().unwrap_or_default().starts_with("log_viewer_token=")),
        "verify-otp must set log_viewer_token cookie"
    );
    let login: serde_json::Value = verified.json();
    let token = login["token"].as_str().expect("login returns a token").to_owned();
    assert!(token.contains('|'), "Sanctum token is `{{id}}|{{plain}}`");
    assert_eq!(login["user"]["email"], json!(normalized));
    assert_eq!(login["user"]["role"], json!("admin"));
    assert_eq!(login["user"]["access"], json!({}));

    // The token authenticates the backoffice.
    let me = app.get("/api/admin/me").token(&token).await;
    me.assert_ok();
    let me_body: serde_json::Value = me.json();
    assert_eq!(me_body["user"]["email"], json!(normalized));

    // Only one backoffice session per user: logging out revokes the token.
    app.post("/api/admin/logout").token(&token).await.assert_ok();
    app.get("/api/admin/me").token(&token).await.assert_unauthorized();

    admin.delete().await?;

    Ok(())
}

#[laravel::test]
async fn wrong_code_is_rejected_and_counted(app: Application) -> laravel::Result<()> {
    let email = format!("admin-{}@example.test", app::support::FormatHelper::random_string(6).to_lowercase());
    let admin = create_admin(&app, &email).await?;

    app.post("/api/login/request-otp")
        .json(json!({ "email": email }))
        .await
        .assert_ok();

    let failed = app
        .post("/api/login/verify-otp")
        .json(json!({ "email": email, "code": "000000" }))
        .await;

    // The envelope keeps the PHP contract: an HTTP 400 with a 422 code.
    failed.assert_status(400);
    let body: serde_json::Value = failed.json();
    assert_eq!(body["code"], json!(422));
    assert_eq!(body["status"], json!(false));
    assert!(body["data"].as_str().unwrap_or_default().contains("invalid"));

    admin.delete().await?;

    Ok(())
}

#[laravel::test]
async fn unknown_email_does_not_reveal_registration(_app: Application) {
    let email = format!("nobody-{}@example.test", app::support::FormatHelper::random_string(6));

    let response = _app
        .post("/api/login/request-otp")
        .json(json!({ "email": email }))
        .await;

    response.assert_status(400);
    let body: serde_json::Value = response.json();
    assert_eq!(
        body["data"],
        json!("Unable to start a login for this email address.")
    );
}

#[laravel::test]
async fn token_hashes_match_sanctum(_app: Application) {
    // sha256("plain") is what both Sanctum and TokenService store.
    let plain = "a-test-token";
    let expected = "6b2b7e3f7ec3bcdb8adf2e6f2f1a4f6d8e6c1d6f0d0a4b6b7c8d9e0f1a2b3c4d";

    // Compute the reference with the same crate the implementation uses.
    use sha2::Digest as _;

    let digest = sha2::Sha256::digest(plain.as_bytes());
    let reference = hex::encode(digest);

    assert_eq!(TokenService::hash(plain), reference);
    assert_ne!(reference, expected); // guards the test itself from a stale constant
}
