//! Phase 0 smoke tests: the application boots, serves the API, and reads its config.

use app::config::services::Services;
use laravel::testing::prelude::*;

#[laravel::test]
async fn version_endpoint_reports_the_framework(app: Application) {
    app.get("/api/version").await.assert_ok().assert_see("middleware-payment");
}

#[laravel::test]
async fn health_route_is_registered(app: Application) {
    app.get("/up").await.assert_ok();
}

#[laravel::test]
async fn services_section_reads_the_environment(app: Application) {
    // The section is registered and readable from the application's config.
    let services = app.config().section::<Services>();

    assert_eq!(services.admin_otp_max_attempts, 5);
    assert_eq!(services.backoffice_token_ttl_minutes, 2880);
}

#[test]
fn services_section_defaults_match_the_php_config() {
    let services = Services::default();

    assert_eq!(services.server_port, 2000);
    assert_eq!(services.admin_otp_ttl_minutes, 10);
    assert_eq!(services.admin_otp_resend_cooldown_seconds, 60);
    assert_eq!(services.admin_otp_max_per_day, 3);
    assert!(!services.default_sandbox);
}
