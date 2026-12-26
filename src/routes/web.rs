//! Web routes: the backoffice shell that the React app mounts into.
//!
//! The PHP app serves one Blade shell (`backoffice.blade.php`) for every page
//! and lets the client-side router pick the screen. The shell is reproduced
//! here, and the built Vite assets are served from `public/build`.

use laravel::http::{File, Redirect, Request, Response};
use laravel::prelude::*;
use laravel::view::{Html, vite, vite_react_refresh};

pub fn routes(route: &mut Router) {
    // `/` redirects to the dashboard, as `Route::redirect('/', '/dashboard')`.
    route.get("/", || async { Redirect::to("/dashboard") });

    // The shell answers the login page, the dashboard, and every admin
    // resource page; the React router decides what to render.
    route.get("/login", backoffice_shell);
    // `log_viewer_token` is issued unencrypted by `/api/login/verify-otp`, so
    // skip `EncryptCookies` here so logout can read and revoke it.
    route
        .post("/logout", logout)
        .without_middleware::<laravel::cookie::EncryptCookies>();
    route.get("/dashboard", backoffice_shell);
    route.get("/admin/{resource}", backoffice_shell);
    route.get("/admin/{resource}/create", backoffice_shell);
    route.get("/admin/{resource}/{id}", backoffice_shell);
    route.get("/admin/{resource}/{id}/edit", backoffice_shell);

    // Vite's built assets.
    route.get("/build/{path}", built_asset);

    // Log viewer API compatible with the backoffice UI (`opcodesio/log-viewer`).
    // `log_viewer_token` is issued unencrypted by the `/api` login route, so skip
    // `EncryptCookies` (and `PreventRequestForgery`, since auth is Bearer/token cookie).
    route
        .prefix("/log-viewer/api")
        .without_middleware::<laravel::cookie::EncryptCookies>()
        .without_middleware::<laravel::http::middleware::PreventRequestForgery>()
        .group(|route| {
            route.get("/files", crate::http::handlers::log_viewer::files);
            route.get("/logs", crate::http::handlers::log_viewer::logs);
            route.post(
                "/files/{identifier}/clear-cache",
                crate::http::handlers::log_viewer::clear_cache,
            );
            route.delete(
                "/files/{identifier}",
                crate::http::handlers::log_viewer::delete_file,
            );
            route.get(
                "/files/{identifier}/download",
                crate::http::handlers::log_viewer::download_file,
            );
        });
}

/// `POST /logout`: revoke the cookie-backed backoffice token and clear it.
async fn logout(request: Request) -> Response {
    if let Some(token) = request.cookie("log_viewer_token") {
        let _ = crate::services::system::token_service::TokenService::revoke(&token).await;
    }

    Redirect::to("/login")
        .without_cookie("log_viewer_token")
        .into_response()
}

/// The backoffice HTML shell (`backoffice.blade.php`).
async fn backoffice_shell() -> Html {
    Html::raw(format!(
        r#"<!DOCTYPE html>
<html lang="en">
    <head>
        <meta charset="utf-8">
        <meta name="viewport" content="width=device-width, initial-scale=1">
        <title>Backoffice - Middleware Payment</title>
        <script>
            (function() {{
                try {{
                    var theme = localStorage.getItem('backoffice_theme') || (window.matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light');
                    document.documentElement.setAttribute('data-theme', theme);
                }} catch(e) {{}}
            }})();
        </script>
        <style>
            html, body {{ margin: 0; padding: 0; min-height: 100vh; font-family: -apple-system, BlinkMacSystemFont, 'Segoe UI', Roboto, sans-serif; }}
            [data-theme="dark"] body {{ background: #0b0f17; color: #f3f4f6; }}
            [data-theme="light"] body {{ background: #f8fafc; color: #0f172a; }}
            .initial-preloader {{
                min-height: 100vh;
                display: flex;
                flex-direction: column;
                align-items: center;
                justify-content: center;
                gap: 16px;
            }}
            .initial-mark {{
                width: 52px;
                height: 52px;
                border-radius: 14px;
                background: linear-gradient(135deg, #0284c7 0%, #6366f1 100%);
                color: #ffffff;
                display: grid;
                place-items: center;
                font-size: 19px;
                font-weight: 800;
                box-shadow: 0 8px 24px rgba(2, 132, 199, 0.35);
            }}
            .initial-spinner {{
                width: 22px;
                height: 22px;
                border: 2.5px solid rgba(150, 150, 150, 0.25);
                border-top-color: #0284c7;
                border-radius: 50%;
                animation: init-spin 0.8s linear infinite;
            }}
            @keyframes init-spin {{
                0% {{ transform: rotate(0deg); }}
                100% {{ transform: rotate(360deg); }}
            }}
        </style>
        {react_refresh}{assets}
    </head>
    <body>
        <div id="backoffice-root">
            <div class="initial-preloader">
                <div class="initial-mark">MP</div>
                <div class="initial-spinner"></div>
            </div>
        </div>
    </body>
</html>"#,
        react_refresh = vite_react_refresh(),
        // The same entries the Blade shell loads.
        assets = vite(["resources/css/app.css", "resources/js/app.tsx"]),
    ))
}

/// A file under `public/build`, served with caching and range support.
///
/// The path is resolved against the build directory and rejected when it
/// escapes it (`..`), so no other file can be read.
async fn built_asset(Params(path): Params<String>) -> Response {
    let base = std::path::Path::new("public/build");
    let candidate = base.join(&path);

    let resolved = candidate.components().fold(std::path::PathBuf::new(), |mut acc, component| {
        match component {
            std::path::Component::ParentDir => {
                acc.pop();
            }
            std::path::Component::CurDir => {}
            other => acc.push(other),
        }
        acc
    });

    if !resolved.starts_with(base) || !resolved.is_file() {
        return (laravel::http::StatusCode::NOT_FOUND, "Not Found").into_response();
    }

    File::new(resolved.to_string_lossy().to_string()).into_response()
}
