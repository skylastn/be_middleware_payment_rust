//! Feature tests for Google OAuth backoffice endpoints.

use app::enums::UserRole;
use app::models::User;
use app::services::RedisService;
use laravel::testing::prelude::*;
use serde_json::Value;

#[laravel::test]
async fn google_config_and_invalid_callback_and_exchange(_app: Application) -> laravel::Result<()> {
    let cfg = _app.get("/api/auth/google/config").await;
    cfg.assert_ok();
    let body: Value = cfg.json();
    assert!(body.get("enabled").is_some());

    // User cancellation redirects back to /login with error query.
    let cancelled = _app
        .get("/api/auth/google/callback?error=access_denied")
        .await;
    cancelled.assert_status(302);
    let loc = cancelled
        .headers()
        .get("location")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    assert!(loc.starts_with("/login?google_error="));

    // Invalid exchange code is rejected (HTTP 400 with envelope code 422, matching auth_error_response).
    let invalid = _app
        .post("/api/auth/google/exchange")
        .json(serde_json::json!({ "code": "bad-code" }))
        .await;
    invalid.assert_status(400);
    assert_eq!(invalid.json()["code"], 422);

    // Valid single-use exchange code issues a token + cookie and cannot be replayed.
    let email = format!("gauth-{}@example.test", app::support::FormatHelper::random_string(8));
    let user = laravel::model::create!(User {
        name: String::from("Google Tester"),
        email: email.clone(),
        password: String::from("$2y$10$92IXUNpkjO0rOQ5byMi.Ye4oKoEa3Ro9llC/.og/at2.uheWG/igi"),
        role: UserRole::Admin,
        access_role_id: None,
        email_verified_at: None,
        remember_token: None,
    })
    .await?;

    let exchange_code = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    RedisService::set_json(
        &format!("oauth_google_exchange:{exchange_code}"),
        &serde_json::json!({ "user_id": user.id, "email": email }),
        Some(60),
    )
    .await?;

    let exchanged = _app
        .post("/api/auth/google/exchange")
        .json(serde_json::json!({ "code": exchange_code }))
        .await;
    exchanged.assert_ok();
    let login: Value = exchanged.json();
    assert!(login["token"].as_str().is_some_and(|t| !t.is_empty()));
    assert_eq!(login["user"]["email"], email);
    assert!(
        exchanged
            .headers()
            .get_all("set-cookie")
            .iter()
            .any(|v| v.to_str().unwrap_or_default().starts_with("log_viewer_token=")),
        "expected Set-Cookie: log_viewer_token on Google exchange"
    );

    // Replaying the same exchange code fails.
    let replay = _app
        .post("/api/auth/google/exchange")
        .json(serde_json::json!({ "code": exchange_code }))
        .await;
    replay.assert_status(400);
    assert_eq!(replay.json()["code"], 422);

    Ok(())
}
