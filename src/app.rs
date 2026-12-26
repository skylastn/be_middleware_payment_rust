use laravel::foundation::ApplicationBuilder;
use laravel::{Application, inertia};

use crate::http::middleware::HandleInertiaRequests;
use crate::routes;

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_config(crate::config::register)
        .with_services(|app| {
            // The bearer-token guard the backoffice routes authenticate with.
            app.singleton(|_| async { Ok::<_, laravel::Error>(crate::http::sanctum_guard::SanctumGuard) });
            // The Redis queue with the PHP app's key layout and payloads, so
            // both apps share one queue during the cutover.
            crate::queue::register(app);
            // Register the PHP-compatible `smtp` mail driver.
            crate::mail::register(app);
        })
        .with_commands(|commands, _| {
            commands.add::<crate::console::prune_expired_tokens::PruneExpiredTokens>();
            // The framework's queue:* commands read `job_id`/`error` columns,
            // but the shared PHP `failed_jobs` table has `uuid`/`exception`.
            commands.add::<crate::console::queue_failed::QueueFailed>();
            commands.add::<crate::console::queue_flush::QueueFlush>();
            commands.add::<crate::console::queue_forget::QueueForget>();
            commands.add::<crate::console::queue_retry::QueueRetry>();
        })
        .with_routing(|routing, _| {
            routing.web(routes::web::routes).api(routes::api::routes).health("/up");
        })
        .with_middleware(|middleware, config| {
            // Trust reverse-proxy headers according to `TRUSTED_PROXIES` (matching PHP).
            let proxies = config
                .section::<crate::config::services::Services>()
                .trusted_proxies();
            if let Err(error) = middleware.try_trust_proxies(&proxies) {
                tracing::warn!("invalid TRUSTED_PROXIES entry; leaving proxy trust unset: {error}");
            }
            // Answer preflight requests and add the headers of `config/cors.php`.
            middleware.global.append(laravel::http::middleware::HandleCors::default());
            middleware.web(|web| {
                web.append(inertia::middleware(HandleInertiaRequests));
            });
        })
}

pub fn create() -> Application {
    configure().create()
}
