//! Web routes: the backoffice shell that the React app mounts into.
//!
//! The PHP app serves one Blade shell (`backoffice.blade.php`) for every page
//! and lets the client-side router pick the screen. The shell is reproduced
//! here, and the built Vite assets are served from `public/build`.

use laravel::http::{File, Redirect, Request, Response, StatusCode};
use laravel::prelude::*;
use laravel::view::{Html, vite, vite_react_refresh};

use crate::services::system::branding_service::{
    BrandingService, escape_html, escape_json_for_script, fallback_favicon_svg, sanitize_hex_color,
};

pub fn routes(route: &mut Router) {
    // `/` redirects to the dashboard, as `Route::redirect('/', '/dashboard')`.
    route.get("/", || async { Redirect::to("/dashboard") });

    // Dynamic branding favicon and uploaded branding assets.
    route.get("/favicon.ico", favicon);
    route.get("/storage/branding/{filename}", branding_asset);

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

/// `GET /favicon.ico`: serve the configured favicon, redirect to an external URL,
/// or fall back to a generated SVG badge so browsers never get a 404 HTML page.
async fn favicon() -> Response {
    let branding = BrandingService::get().await;
    let url = branding.favicon_url.trim();

    if let Some(filename) = url.strip_prefix(crate::services::system::branding_service::BRANDING_STORAGE_PREFIX) {
        if crate::support::media_storage::is_s3_active()
            && let Some(signed) = crate::support::media_storage::signed_url(&format!("branding/{filename}")).await
        {
            return redirect_no_cache(&signed);
        }
        if let Some((path, content_type)) = BrandingService::resolve_asset_file(filename).await
            && let Ok(bytes) = tokio::fs::read(path).await
        {
            return binary_response(bytes, content_type, "public, max-age=300");
        }
    }

    if url.starts_with("http://") || url.starts_with("https://") {
        return redirect_no_cache(url);
    }

    binary_response(
        fallback_favicon_svg(&branding).into_bytes(),
        "image/svg+xml; charset=utf-8",
        "public, max-age=300",
    )
}

fn redirect_no_cache(url: &str) -> Response {
    let mut response = Redirect::to(url).into_response();
    response.headers_mut().insert(
        http::header::CACHE_CONTROL,
        http::HeaderValue::from_static("no-cache"),
    );
    response
}

/// `GET /storage/branding/{filename}`: serve uploaded branding images safely
/// even when the reverse proxy forwards `/storage/` to the container.
async fn branding_asset(Params(filename): Params<String>) -> Response {
    if crate::support::media_storage::is_s3_active()
        && let Some(signed) = crate::support::media_storage::signed_url(&format!("branding/{filename}")).await
    {
        return redirect_no_cache(&signed);
    }

    let Some((path, content_type)) = BrandingService::resolve_asset_file(&filename).await else {
        return (StatusCode::NOT_FOUND, "Not Found").into_response();
    };
    let Ok(bytes) = tokio::fs::read(path).await else {
        return (StatusCode::NOT_FOUND, "Not Found").into_response();
    };

    binary_response(bytes, content_type, "public, max-age=86400")
}

fn binary_response(bytes: Vec<u8>, content_type: &'static str, cache_control: &'static str) -> Response {
    let mut response = Response::new(bytes).with_status(StatusCode::OK);
    let headers = response.headers_mut();
    headers.insert(
        http::header::CONTENT_TYPE,
        http::HeaderValue::from_static(content_type),
    );
    headers.insert(
        http::header::X_CONTENT_TYPE_OPTIONS,
        http::HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        http::header::CACHE_CONTROL,
        http::HeaderValue::from_static(cache_control),
    );
    response
}

/// The backoffice HTML shell (`backoffice.blade.php`).
async fn backoffice_shell() -> Html {
    let branding = BrandingService::get().await;
    let title = escape_html(&branding.title);
    let app_name = escape_html(&branding.app_name);
    let short_name = escape_html(&branding.short_name);
    let accent_color = sanitize_hex_color(&branding.accent_color);
    let favicon_href = if branding.favicon_url.is_empty() {
        String::from("/favicon.ico")
    } else {
        escape_html(&branding.favicon_url)
    };
    let apple_touch_tag = if branding.apple_touch_icon_url.is_empty() {
        String::new()
    } else {
        format!(
            "\n        <link rel=\"apple-touch-icon\" href=\"{}\">",
            escape_html(&branding.apple_touch_icon_url)
        )
    };
    let preloader_mark = if branding.logo_url.is_empty() {
        format!(r#"<div class="initial-mark">{short_name}</div>"#)
    } else {
        format!(
            r#"<div class="initial-mark" style="background: transparent;"><img src="{}" alt="{app_name}"></div>"#,
            escape_html(&branding.logo_url)
        )
    };
    let branding_json = escape_json_for_script(
        &serde_json::to_string(&branding).unwrap_or_else(|_| String::from("{}")),
    );

    Html::raw(format!(
        r#"<!DOCTYPE html>
<html lang="en">
    <head>
        <meta charset="utf-8">
        <meta name="viewport" content="width=device-width, initial-scale=1">
        <title>{title}</title>
        <link rel="icon" href="{favicon_href}">
        <link rel="shortcut icon" href="{favicon_href}">{apple_touch_tag}
        <script>
            window.__APP_BRANDING__ = {branding_json};
            (function() {{
                try {{
                    var theme = localStorage.getItem('backoffice_theme') || (window.matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light');
                    document.documentElement.setAttribute('data-theme', theme);
                }} catch(e) {{}}
            }})();
        </script>
        <style>
            :root {{ --brand-accent: {accent_color}; }}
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
                background: linear-gradient(135deg, {accent_color} 0%, #6366f1 100%);
                color: #ffffff;
                display: grid;
                place-items: center;
                font-size: 19px;
                font-weight: 800;
                box-shadow: 0 8px 24px rgba(2, 132, 199, 0.35);
                overflow: hidden;
            }}
            .initial-mark img {{ width: 100%; height: 100%; object-fit: cover; display: block; }}
            .initial-spinner {{
                width: 22px;
                height: 22px;
                border: 2.5px solid rgba(150, 150, 150, 0.25);
                border-top-color: {accent_color};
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
                {preloader_mark}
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
