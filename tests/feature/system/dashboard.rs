//! Dashboard parity (`DashboardService::monitoringData`).

use app::enums::{OrderStatus, PaymentModeType, UserRole};
use app::models::{Order, User};
use laravel::model::create;
use laravel::testing::prelude::*;
use serde_json::json;

async fn admin_token(_app: &Application) -> laravel::Result<String> {
    let hash = laravel::hash::make("password").await?;
    let user = create!(User {
        name: String::from("Admin"),
        email: format!("dash-{}@example.test", app::support::FormatHelper::random_string(8)),
        email_verified_at: None,
        password: String::from(hash.as_str()),
        role: UserRole::Admin,
        access_role_id: None,
        remember_token: None,
    })
    .await?;
    let (token, _) = app::services::TokenService::issue_backoffice_token(&user, 60).await?;

    Ok(token)
}

async fn order(status: OrderStatus) -> laravel::Result<Order> {
    create!(Order {
        id: format!("{}-{}", chrono::Utc::now().format("%Y%m%d"), app::support::FormatHelper::random_string(5)),
        payment_repository_id: None,
        r#type: String::from("DSH"),
        reference: format!("DSH-{}", app::support::FormatHelper::random_string(10)),
        name: None,
        payment_method: Some(String::from("VA")),
        amount: laravel::numeric::Decimal::from(1000_i64),
        expired_at: None,
        value: None,
        address: None,
        phone: None,
        status: Some(status),
        mode: PaymentModeType::Sandbox,
        email: None,
        request: None,
        response: None,
        callback: None,
        url: None,
        return_url: None,
        notes: None,
        gateway_reference: None,
        gateway_bill_number: None,
    })
    .await
}

#[laravel::test]
async fn the_dashboard_reports_the_order_mix(_app: Application) -> laravel::Result<()> {
    let token = admin_token(&_app).await?;

    // Counts are relative: the shared database already holds orders, so the
    // test compares before and after its own rows.
    let before = _app
        .get("/api/admin/dashboard")
        .header("Authorization", format!("Bearer {token}"))
        .await;
    before.assert_ok();
    let before: serde_json::Value = before.json();
    let orders_before = before["summary"]["orders"].as_i64().unwrap_or(0);
    let success_before = before["summary"]["paidOrders"].as_i64().unwrap_or(0);

    for _ in 0..2 {
        order(OrderStatus::Success).await?;
    }
    order(OrderStatus::Failed).await?;

    let after = _app
        .get("/api/admin/dashboard")
        .header("Authorization", format!("Bearer {token}"))
        .await;
    after.assert_ok();
    let after: serde_json::Value = after.json();

    assert_eq!(after["summary"]["orders"].as_i64().unwrap_or(0), orders_before + 3);
    assert_eq!(after["summary"]["paidOrders"].as_i64().unwrap_or(0), success_before + 2);

    // The pie degrees add up to at most a full circle.
    let success_deg = after["statusMix"]["successDeg"].as_f64().unwrap_or(0.0);
    let pending_deg = after["statusMix"]["pendingDeg"].as_f64().unwrap_or(0.0);
    assert!((0.0..=360.0).contains(&success_deg));
    assert!((0.0..=360.0).contains(&pending_deg));

    // The payload has every documented section.
    for key in ["summary", "statusCounts", "statusMix", "modeCounts", "recentOrders", "projects", "repositories", "filters", "updatedAt"] {
        assert!(after.get(key).is_some(), "missing {key}");
    }
    assert!(after["recentOrders"].as_array().map(Vec::len).unwrap_or(0) <= 12);

    Ok(())
}

#[laravel::test]
async fn the_dashboard_honours_the_date_filters(_app: Application) -> laravel::Result<()> {
    let token = admin_token(&_app).await?;
    order(OrderStatus::Success).await?;

    // A window in the past excludes today's order.
    let past = _app
        .get("/api/admin/dashboard?start_date=2020-01-01&end_date=2020-01-31")
        .header("Authorization", format!("Bearer {token}"))
        .await;
    past.assert_ok();
    let past: serde_json::Value = past.json();
    assert_eq!(past["summary"]["orders"].as_i64().unwrap_or(-1), 0);
    assert_eq!(past["filters"]["startDate"], json!("2020-01-01"));

    // A wide window includes it.
    let wide = _app
        .get("/api/admin/dashboard?start_date=2020-01-01&end_date=2099-12-31")
        .header("Authorization", format!("Bearer {token}"))
        .await;
    let wide: serde_json::Value = wide.json();
    assert!(wide["summary"]["orders"].as_i64().unwrap_or(0) > 0);

    Ok(())
}

#[laravel::test]
async fn the_dashboard_needs_a_token(_app: Application) {
    _app.get("/api/admin/dashboard").await.assert_unauthorized();
}

#[test]
fn mode_values_match_the_php_helper() {
    use app::services::system::dashboard_service::mode_value;

    assert_eq!(mode_value(Some(PaymentModeType::Sandbox)), "sandbox");
    assert_eq!(mode_value(Some(PaymentModeType::Prod)), "prod");
    assert_eq!(mode_value(None), "UNKNOWN");
}
