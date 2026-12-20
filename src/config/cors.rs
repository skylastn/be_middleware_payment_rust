//! Cross-origin resource sharing, mirroring `config/cors.php`.

use laravel::config::Env;
use laravel::config::cors::Allowed;

/// The origins allowed to call the API, from `CORS_ALLOWED_ORIGINS`.
///
/// A comma-separated list, read like the PHP config: it falls back to the
/// application URL, and empty entries are dropped. `*` allows every origin,
/// which is safe only for a genuinely public API, so it is not the default.
///
/// The fallback is `app_url`, the resolved `APP_URL`: the raw environment no
/// longer carries it by the time application config runs, because the `app`
/// section has already read it.
pub fn allowed_origins(env: &Env, app_url: &str) -> Allowed<laravel::http::HeaderValue> {
    let configured: String = env.get("CORS_ALLOWED_ORIGINS").unwrap_or_default();
    let raw = if configured.trim().is_empty() {
        app_url.to_owned()
    } else {
        configured
    };

    let origins: Vec<String> = raw
        .split(',')
        .map(|origin| origin.trim().to_owned())
        .filter(|origin| !origin.is_empty())
        .collect();

    if origins.iter().any(|origin| origin == "*") {
        return Allowed::Any;
    }

    let values: Vec<laravel::http::HeaderValue> = origins
        .iter()
        .filter_map(|origin| laravel::http::HeaderValue::from_str(origin).ok())
        .collect();

    if values.is_empty() {
        // No origin configured means no cross-origin caller: the browser
        // frontend is served from the same origin.
        return Allowed::Only(Vec::new());
    }

    Allowed::only(values)
}

/// Apply the CORS document to the config.
pub fn cors(env: &Env, app_url: &str) -> laravel::config::cors::Cors {
    laravel::config::cors::Cors {
        // The PHP app answers `api/*`, the built assets, and storage paths.
        paths: ["api/*", "build/*", "storage/*"]
            .into_iter()
            .map(str::to_owned)
            .collect(),
        origins: allowed_origins(env, app_url),
        // The PHP config allows any method and header, without credentials.
        credentials: false,
        ..laravel::config::cors::Cors::default()
    }
}
