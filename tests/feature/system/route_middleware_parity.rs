//! Route middleware parity with the PHP app (`routes/api.php`).
//!
//! The PHP routes put `admin` on every payment-resource mutation and on
//! project management, `access:dashboard` on the dashboard, `access:...:write`
//! on order writes, repository test-order and UAT writes. These tests lock
//! the same rules in Rust.

use app::enums::{AccessResource, AccessScope, UserRole};
use app::models::{AccessRole, AccessRolePermission, User};
use laravel::model::create;
use laravel::testing::prelude::*;
use serde_json::json;

async fn admin_token(_app: &Application) -> laravel::Result<String> {
    let hash = laravel::hash::make("password").await?;
    let user = create!(User {
        name: String::from("Admin"),
        email: format!("mw-{}@example.test", app::support::FormatHelper::random_string(8)),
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

/// A sub-role user with the given permissions.
async fn sub_role_token(
    _app: &Application,
    permissions: &[(AccessResource, AccessScope, bool)],
) -> laravel::Result<String> {
    let role = create!(AccessRole {
        name: String::from("Scoped"),
        key: format!("mw-{}", app::support::FormatHelper::random_string(8)),
        description: None,
        is_active: true,
    })
    .await?;

    for (resource, scope, can_write) in permissions {
        create!(AccessRolePermission {
            access_role_id: role.id,
            resource: *resource,
            scope: *scope,
            can_write: *can_write,
        })
        .await?;
    }

    let hash = laravel::hash::make("password").await?;
    let user = create!(User {
        name: String::from("Scoped"),
        email: format!("mws-{}@example.test", app::support::FormatHelper::random_string(8)),
        email_verified_at: None,
        password: String::from(hash.as_str()),
        role: UserRole::User,
        access_role_id: Some(role.id),
        remember_token: None,
    })
    .await?;
    let (token, _) = app::services::TokenService::issue_backoffice_token(&user, 60).await?;

    Ok(token)
}

#[laravel::test]
async fn payment_resource_mutations_are_admin_only(_app: Application) -> laravel::Result<()> {
    // A sub-role with read + write on the resource may list it but not change
    // it: PHP adds `admin` inside the `access:...` group on every mutation.
    let token = sub_role_token(
        &_app,
        &[
            (AccessResource::PaymentCategory, AccessScope::All, true),
            (AccessResource::PaymentMethod, AccessScope::All, true),
            (AccessResource::PaymentGateway, AccessScope::All, true),
            (AccessResource::Repository, AccessScope::All, true),
            (AccessResource::Setting, AccessScope::All, true),
            (AccessResource::Project, AccessScope::All, true),
        ],
    )
    .await?;
    let auth = format!("Bearer {token}");

    for path in [
        "/api/admin/payment-categories",
        "/api/admin/payment-methods",
        "/api/admin/payment-gateways",
        "/api/admin/payment-repositories",
        "/api/admin/settings",
        "/api/admin/projects",
    ] {
        let read = _app.get(path).header("Authorization", &auth).await;
        read.assert_ok();
    }

    let mutations: [(&str, &str, serde_json::Value); 12] = [
        ("POST", "/api/admin/payment-categories/create", json!({"key": "k", "title": "t"})),
        ("PUT", "/api/admin/payment-categories/1", json!({"key": "k", "title": "t"})),
        ("DELETE", "/api/admin/payment-categories/1", json!({})),
        ("POST", "/api/admin/payment-methods/create", json!({})),
        ("PUT", "/api/admin/payment-methods/1", json!({})),
        ("POST", "/api/admin/payment-methods/1/toggle", json!({})),
        ("PATCH", "/api/admin/payment-methods/1/toggle", json!({})),
        ("DELETE", "/api/admin/payment-methods/1", json!({})),
        ("POST", "/api/admin/payment-gateways/create", json!({})),
        ("PUT", "/api/admin/payment-gateways/1", json!({})),
        ("DELETE", "/api/admin/payment-gateways/1", json!({})),
        ("POST", "/api/admin/payment-repositories/create", json!({})),
    ];
    for (method, path, body) in mutations {
        let response = _app
            .request(laravel::http::Method::from_bytes(method.as_bytes()).unwrap(), path)
            .header("Authorization", &auth)
            .json(body)
            .await;
        response.assert_forbidden();
    }

    Ok(())
}

#[laravel::test]
async fn the_dashboard_needs_dashboard_access_and_gateway_history_is_admin_only(
    _app: Application,
) -> laravel::Result<()> {
    let token = sub_role_token(
        &_app,
        &[
            (AccessResource::Dashboard, AccessScope::All, false),
            (AccessResource::Project, AccessScope::All, false),
        ],
    )
    .await?;
    let auth = format!("Bearer {token}");

    // `access:dashboard` allows a sub-role that holds the dashboard resource.
    _app.get("/api/admin/dashboard").header("Authorization", &auth).await.assert_ok();

    // `access:project` alone does not grant the dashboard.
    let project_only = sub_role_token(&_app, &[(AccessResource::Project, AccessScope::All, false)]).await?;
    _app.get("/api/admin/dashboard")
        .header("Authorization", format!("Bearer {project_only}"))
        .await
        .assert_forbidden();

    // Gateway history is `admin` only in PHP.
    _app.get("/api/admin/gateway-history")
        .header("Authorization", &auth)
        .await
        .assert_forbidden();

    let admin = admin_token(&_app).await?;
    let response = _app
        .get("/api/admin/gateway-history")
        .header("Authorization", format!("Bearer {admin}"))
        .await;
    // An admin reaches the handler (it may then answer 404 if no repository
    // exists; that is not a 403).
    assert_ne!(response.status().as_u16(), 403);

    Ok(())
}

#[laravel::test]
async fn order_writes_need_order_write_access(_app: Application) -> laravel::Result<()> {
    // Read-only `order` grant: can list, cannot resend or set success.
    let reader = sub_role_token(&_app, &[(AccessResource::Order, AccessScope::All, false)]).await?;
    let auth = format!("Bearer {reader}");

    _app.get("/api/admin/orders").header("Authorization", &auth).await.assert_ok();
    _app.post("/api/admin/orders/unknown/resend-callback")
        .header("Authorization", &auth)
        .await
        .assert_forbidden();
    _app.post("/api/admin/orders/unknown/set-success")
        .header("Authorization", &auth)
        .await
        .assert_forbidden();

    // Writer grant: reaches the handler (unknown order is not 403).
    let writer = sub_role_token(&_app, &[(AccessResource::Order, AccessScope::All, true)]).await?;
    let response = _app
        .post("/api/admin/orders/unknown/resend-callback")
        .header("Authorization", format!("Bearer {writer}"))
        .await;
    assert_ne!(response.status().as_u16(), 403);

    Ok(())
}

#[laravel::test]
async fn repository_test_order_and_uat_writes_need_write_access(_app: Application) -> laravel::Result<()> {
    let reader = sub_role_token(
        &_app,
        &[
            (AccessResource::Repository, AccessScope::All, false),
            (AccessResource::Uat, AccessScope::All, false),
        ],
    )
    .await?;
    let auth = format!("Bearer {reader}");

    _app.get("/api/admin/payment-repositories")
        .header("Authorization", &auth)
        .await
        .assert_ok();
    _app.get("/api/uat/orders")
        .header("Authorization", &auth)
        .await
        .assert_ok();

    // Read-only repository cannot test-order.
    _app.post("/api/admin/payment-repositories/unknown/test-order")
        .header("Authorization", &auth)
        .json(json!({}))
        .await
        .assert_forbidden();

    // Read-only UAT cannot use the write tools.
    for path in [
        "/api/uat/bank-agi/generate-qr",
        "/api/uat/bank-agi/notify",
        "/api/uat/bank-agi/query-status",
        "/api/uat/bank-agi/probe",
    ] {
        _app.post(path)
            .header("Authorization", &auth)
            .json(json!({}))
            .await
            .assert_forbidden();
    }

    Ok(())
}
