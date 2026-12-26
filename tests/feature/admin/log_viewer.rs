//! Feature tests for `/log-viewer/api/*` (admin-only, Bearer or cookie auth).

use app::enums::UserRole;
use app::models::User;
use app::services::system::token_service::TokenService;
use laravel::testing::prelude::*;
use serde_json::Value;

async fn token_for(role: UserRole) -> laravel::Result<String> {
    let email = format!("lv-{}@example.test", app::support::FormatHelper::random_string(8));
    let user = laravel::model::create!(User {
        name: String::from("Log Viewer Tester"),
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
async fn log_viewer_requires_admin_auth(_app: Application) -> laravel::Result<()> {
    _app.get("/log-viewer/api/files").await.assert_status(401);

    let sub_token = token_for(UserRole::User).await?;
    _app.get("/log-viewer/api/files")
        .header("Authorization", format!("Bearer {sub_token}"))
        .await
        .assert_status(403);

    Ok(())
}

#[laravel::test]
async fn admin_can_list_filter_clear_cache_and_delete_log_files(_app: Application) -> laravel::Result<()> {
    let token = token_for(UserRole::Admin).await?;
    let logs_dir = laravel::config().app.storage_path("logs");
    tokio::fs::create_dir_all(&logs_dir).await?;

    let name = format!("test-lv-{}.log", app::support::FormatHelper::random_string(8));
    let file_path = logs_dir.join(&name);
    struct RemoveOnDrop(std::path::PathBuf);
    impl Drop for RemoveOnDrop {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }
    let _cleanup = RemoveOnDrop(file_path.clone());
    tokio::fs::write(
        &file_path,
        concat!(
            "{\"time\":\"2026-12-26T15:00:00Z\",\"level\":\"info\",\"message\":\"boot ok\"}\n",
            "{\"time\":\"2026-12-26T15:01:00Z\",\"level\":\"error\",\"message\":\"payment boom\"}\n",
        ),
    )
    .await?;

    // Cookie auth works like PHP's `LogViewerTokenAuth`.
    let files_res = _app
        .get("/log-viewer/api/files")
        .header("Cookie", format!("log_viewer_token={token}"))
        .await;
    files_res.assert_ok();
    let files: Value = files_res.json();
    assert!(files.as_array().unwrap().iter().any(|item| item["identifier"] == name));

    // Bearer auth syncs `log_viewer_token` cookie when absent so `window.open(.../download)` works.
    let bearer_files = _app
        .get("/log-viewer/api/files")
        .header("Authorization", format!("Bearer {token}"))
        .await;
    bearer_files.assert_ok();
    assert!(
        bearer_files
            .headers()
            .get_all("set-cookie")
            .iter()
            .any(|value| value.to_str().unwrap_or_default().starts_with("log_viewer_token=")),
        "expected Set-Cookie: log_viewer_token when authenticating via Bearer without cookie"
    );

    // Download works using only the `log_viewer_token` cookie (percent-encoded pipe too).
    let encoded_token = token.replace('|', "%7C");
    let download_res = _app
        .get(format!("/log-viewer/api/files/{name}/download"))
        .header("Cookie", format!("log_viewer_token={encoded_token}"))
        .await;
    download_res.assert_ok();

    let logs_res = _app
        .get(format!(
            "/log-viewer/api/logs?file={name}&query=boom&exclude_levels[]=INFO"
        ))
        .header("Authorization", format!("Bearer {token}"))
        .await;
    logs_res.assert_ok();
    let body: Value = logs_res.json();
    assert_eq!(body["logs"].as_array().unwrap().len(), 1);
    assert_eq!(body["logs"][0]["level"], "ERROR");
    assert_eq!(body["pagination"]["total"], 1);

    _app.post(format!("/log-viewer/api/files/{name}/clear-cache"))
        .header("Authorization", format!("Bearer {token}"))
        .await
        .assert_ok();

    _app.get("/log-viewer/api/logs?file=..%2Fsecret.log")
        .header("Authorization", format!("Bearer {token}"))
        .await
        .assert_status(400);

    _app.delete(format!("/log-viewer/api/files/{name}"))
        .header("Authorization", format!("Bearer {token}"))
        .await
        .assert_ok();

    assert!(!file_path.exists());
    Ok(())
}
