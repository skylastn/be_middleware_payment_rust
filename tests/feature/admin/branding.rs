//! Feature tests for branding API, `/favicon.ico`, `/storage/branding/{file}`, and HTML shell.

use app::enums::UserRole;
use app::models::User;
use app::services::system::branding_service::{BRANDING_STORAGE_PREFIX, BrandingService};
use app::services::system::token_service::TokenService;
use laravel::testing::prelude::*;
use serde_json::Value;

// Minimal valid 1x1 PNG.
const TINY_PNG_DATA_URI: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+ip1sAAAAASUVORK5CYII=";

async fn token_for(role: UserRole) -> laravel::Result<String> {
    let email = format!("br-{}@example.test", app::support::FormatHelper::random_string(8));
    let user = laravel::model::create!(User {
        name: String::from("Branding Tester"),
        email,
        password: String::from("$2y$10$92IXUNpkjO0rOQ5byMi.Ye4oKoEa3Ro9llC/.og/at2.uheWG/igi"),
        role,
        access_role_id: None,
        email_verified_at: None,
        remember_token: None,
    })
    .await?;
    let (plain, _expires_at) = TokenService::issue_backoffice_token(&user, 60).await?;
    Ok(plain)
}

#[laravel::test]
async fn branding_requires_admin_for_management(_app: Application) -> laravel::Result<()> {
    _app.get("/api/branding").await.assert_ok();
    _app.get("/api/admin/branding").await.assert_status(401);
    _app.post("/api/admin/branding")
        .json(serde_json::json!({ "app_name": "Nope" }))
        .await
        .assert_status(401);

    let sub_token = token_for(UserRole::User).await?;
    _app.get("/api/admin/branding")
        .header("Authorization", format!("Bearer {sub_token}"))
        .await
        .assert_status(403);
    _app.post("/api/admin/branding")
        .header("Authorization", format!("Bearer {sub_token}"))
        .json(serde_json::json!({ "app_name": "Nope" }))
        .await
        .assert_status(403);

    Ok(())
}

#[laravel::test]
async fn admin_can_update_upload_serve_and_reset_branding(_app: Application) -> laravel::Result<()> {
    let token = token_for(UserRole::Admin).await?;
    let _ = BrandingService::reset().await;

    // Default fallback SVG favicon works before customization.
    let default_fav = _app.get("/favicon.ico").await;
    default_fav.assert_ok();
    assert!(
        default_fav
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .starts_with("image/svg+xml")
    );

    // Reject SVG uploads and javascript: URLs.
    _app.post("/api/admin/branding")
        .header("Authorization", format!("Bearer {token}"))
        .json(serde_json::json!({
            "favicon_url": "data:image/svg+xml;base64,PHN2Zz48L3N2Zz4="
        }))
        .await
        .assert_status(400);
    _app.post("/api/admin/branding")
        .header("Authorization", format!("Bearer {token}"))
        .json(serde_json::json!({
            "logo_url": "javascript:alert(1)"
        }))
        .await
        .assert_status(400);

    // Valid update + PNG favicon upload.
    let update = _app
        .post("/api/admin/branding")
        .header("Authorization", format!("Bearer {token}"))
        .json(serde_json::json!({
            "app_name": "Anugerah Pay",
            "short_name": "AP",
            "title": "Anugerah Pay </script> Console",
            "tagline": "Unified Payments",
            "accent_color": "#10b981",
            "favicon_url": TINY_PNG_DATA_URI
        }))
        .await;
    update.assert_ok();
    let updated: Value = update.json();
    let favicon_url = updated["data"]["favicon_url"].as_str().unwrap().to_owned();
    assert!(favicon_url.starts_with(BRANDING_STORAGE_PREFIX));
    let filename = favicon_url.strip_prefix(BRANDING_STORAGE_PREFIX).unwrap();

    // Uploaded asset is served directly with nosniff.
    let asset = _app.get(&favicon_url).await;
    asset.assert_ok();
    assert_eq!(
        asset.headers().get("content-type").and_then(|v| v.to_str().ok()),
        Some("image/png")
    );
    assert_eq!(
        asset.headers().get("x-content-type-options").and_then(|v| v.to_str().ok()),
        Some("nosniff")
    );

    // Traversal attempts are rejected.
    _app.get("/storage/branding/..%2Fsecret.png").await.assert_status(404);

    // `/favicon.ico` now serves the uploaded PNG.
    let fav = _app.get("/favicon.ico").await;
    fav.assert_ok();
    assert_eq!(
        fav.headers().get("content-type").and_then(|v| v.to_str().ok()),
        Some("image/png")
    );

    // Shell HTML injects escaped title, favicon link, and script-safe JSON.
    let shell = _app.get("/login").await;
    shell.assert_ok();
    let html = shell.text();
    assert!(html.contains(&format!("<link rel=\"icon\" href=\"{favicon_url}\">")));
    assert!(html.contains("Anugerah Pay &lt;/script&gt; Console"));
    assert!(html.contains("window.__APP_BRANDING__"));
    assert!(!html.contains("Anugerah Pay </script> Console"));

    // Reset removes custom rows and file on disk.
    let reset = _app
        .delete("/api/admin/branding/reset")
        .header("Authorization", format!("Bearer {token}"))
        .await;
    reset.assert_ok();
    assert!(!BrandingService::branding_dir().join(filename).exists());

    let after_reset = _app.get("/favicon.ico").await;
    after_reset.assert_ok();
    assert!(
        after_reset
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .starts_with("image/svg+xml")
    );

    Ok(())
}
