//! The backoffice web shell and its built assets.

use laravel::testing::prelude::*;

#[laravel::test]
async fn the_root_redirects_to_the_dashboard(_app: Application) {
    let response = _app.get("/").await;

    response.assert_redirect_to("/dashboard");
}

#[laravel::test]
async fn logout_clears_cookie_and_redirects_to_login(_app: Application) {
    let response = _app
        .post("/logout")
        .header("Cookie", "log_viewer_token=not-a-real-token")
        .await;

    response.assert_redirect_to("/login");
    let set_cookie = response
        .headers()
        .get("set-cookie")
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    assert!(
        set_cookie.contains("log_viewer_token=") && set_cookie.contains("Max-Age=0"),
        "expected cleared cookie, got: {set_cookie}"
    );
}

#[laravel::test]
async fn logout_revokes_plaintext_log_viewer_token_cookie(_app: Application) -> laravel::Result<()> {
    let email = format!("logout-{}@example.test", app::support::FormatHelper::random_string(8));
    let user = laravel::model::create!(app::models::User {
        name: String::from("Logout Tester"),
        email,
        password: String::from("$2y$10$92IXUNpkjO0rOQ5byMi.Ye4oKoEa3Ro9llC/.og/at2.uheWG/igi"),
        role: app::enums::UserRole::Admin,
        access_role_id: None,
        email_verified_at: None,
        remember_token: None,
    })
    .await?;
    let (token, _expires_at) = app::services::TokenService::issue_backoffice_token(&user, 60).await?;
    assert!(app::services::TokenService::find_valid(&token).await?.is_some());

    let response = _app
        .post("/logout")
        .header("Cookie", format!("log_viewer_token={token}"))
        .await;
    response.assert_redirect_to("/login");

    assert!(
        app::services::TokenService::find_valid(&token).await?.is_none(),
        "expected logout to revoke the plaintext log_viewer_token cookie"
    );
    Ok(())
}

#[laravel::test]
async fn every_backoffice_page_serves_the_shell(_app: Application) {
    for path in [
        "/login",
        "/dashboard",
        "/admin/projects",
        "/admin/projects/create",
        "/admin/projects/7",
        "/admin/projects/7/edit",
    ] {
        let response = _app.get(path).await;
        response.assert_ok();

        let body = response.text();
        assert!(body.contains(r#"<div id="backoffice-root">"#), "{path} serves the shell");
        assert!(body.contains("Backoffice - Middleware Payment"), "{path} keeps the title");
        // The Vite entries are linked from the manifest.
        assert!(body.contains("/build/assets/"), "{path} loads the built assets");
    }
}

#[laravel::test]
async fn a_built_asset_is_served(_app: Application) {
    let manifest = std::fs::read_to_string("public/build/manifest.json").expect("a manifest");
    let manifest: serde_json::Value = serde_json::from_str(&manifest).expect("valid json");
    let file = manifest["resources/js/app.tsx"]["file"].as_str().expect("an entry file");

    let response = _app.get(format!("/build/{file}")).await;
    response.assert_ok();
    assert!(!response.text().is_empty());
}

#[laravel::test]
async fn a_traversal_path_is_not_served(_app: Application) {
    // `..` can never escape the build directory.
    for path in ["/build/../../.env", "/build/..%2f..%2f.env", "/build/nope.js"] {
        let response = _app.get(path).await;
        response.assert_not_found();
    }
}

/// The deployment configs must stay valid and point at the Rust binary.
#[test]
fn deployment_configs_are_present() {
    let nginx = std::fs::read_to_string("deploy/nginx.conf").expect("nginx config");
    assert!(nginx.contains("127.0.0.1:2001"), "nginx proxying to the Rust port");
    assert!(nginx.contains("listen 2000"), "nginx keeps the public port");

    let supervisor = std::fs::read_to_string("deploy/supervisor.conf").expect("supervisor config");
    for command in ["serve", "queue:work", "schedule:work"] {
        assert!(supervisor.contains(command), "supervisor runs {command}");
    }

    let cutover = std::fs::read_to_string("deploy/CUTOVER.md").expect("cutover guide");
    assert!(cutover.contains("Rollback"), "the guide documents a rollback");
}

#[laravel::test]
async fn a_preflight_is_answered_for_an_allowed_origin(_app: Application) {
    // The test env allows the app URL; another origin gets no CORS headers.
    let allowed_origin = laravel::config().app.url.clone();

    let response = _app
        .request(laravel::http::Method::OPTIONS, "/api/version")
        .header("Origin", &allowed_origin)
        .header("Access-Control-Request-Method", "GET")
        .await;

    let headers = response.headers();
    let allow_origin = headers
        .get("access-control-allow-origin")
        .map(|value| value.to_str().unwrap_or_default().to_owned());
    assert_eq!(allow_origin.as_deref(), Some(allowed_origin.as_str()));
    assert!(
        headers.contains_key("access-control-allow-methods")
            || response.status().is_success()
            || response.status().as_u16() == 204
    );

    let foreign = _app
        .request(laravel::http::Method::OPTIONS, "/api/version")
        .header("Origin", "https://evil.invalid")
        .header("Access-Control-Request-Method", "GET")
        .await;
    assert!(
        !foreign.headers().contains_key("access-control-allow-origin"),
        "an unlisted origin gets no CORS grant"
    );
}

#[laravel::test]
async fn the_health_route_answers(_app: Application) {
    _app.get("/up").await.assert_ok();
}

#[test]
fn cors_origins_come_from_the_environment() {
    use app::config::cors::allowed_origins;
    use laravel::config::Env;

    // `Env` reads a map of variables, as the process environment provides.
    let env = |pairs: &[(&str, &str)]| {
        let map: std::collections::HashMap<String, String> = pairs
            .iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect();
        Env::from_iter(map)
    };

    // A list is split and trimmed.
    let origins = allowed_origins(&env(&[("CORS_ALLOWED_ORIGINS", "https://a.test, https://b.test,, ")]), "");
    match origins {
        laravel::config::cors::Allowed::Only(values) => {
            let values: Vec<String> = values.iter().map(|value| value.to_str().unwrap().to_owned()).collect();
            assert_eq!(values, ["https://a.test".to_owned(), "https://b.test".to_owned()]);
        }
        laravel::config::cors::Allowed::Any => panic!("expected an explicit list"),
    }

    // `*` allows everything.
    assert!(matches!(
        allowed_origins(&env(&[("CORS_ALLOWED_ORIGINS", "*")]), ""),
        laravel::config::cors::Allowed::Any
    ));

    // An empty setting falls back to the application URL, which the caller
    // passes in because the raw environment no longer carries it.
    let fallback = allowed_origins(&env(&[("CORS_ALLOWED_ORIGINS", "")]), "https://app.test");
    match fallback {
        laravel::config::cors::Allowed::Only(values) => {
            assert_eq!(values[0].to_str().unwrap(), "https://app.test");
        }
        laravel::config::cors::Allowed::Any => panic!("expected the app url"),
    }
}
