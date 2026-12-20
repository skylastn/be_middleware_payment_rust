//! Users and access roles (`/api/admin/users`, `/api/admin/access-roles`).
//!
//! Both blocks are admin-only, as in the PHP routes.

use app::enums::{AccessResource, AccessScope, UserRole};
use app::models::{AccessRole, AccessRolePermission, User};
use laravel::model::create;
use laravel::testing::prelude::*;
use serde_json::json;

async fn admin_token(_app: &Application) -> laravel::Result<(String, i64)> {
    let hash = laravel::hash::make("password").await?;
    let user = create!(User {
        name: String::from("Admin"),
        email: format!("acc-{}@example.test", app::support::FormatHelper::random_string(8)),
        email_verified_at: None,
        password: String::from(hash.as_str()),
        role: UserRole::Admin,
        access_role_id: None,
        remember_token: None,
    })
    .await?;
    let (token, _) = app::services::TokenService::issue_backoffice_token(&user, 60).await?;

    Ok((token, user.id))
}

#[laravel::test]
async fn a_user_is_created_updated_and_deleted(_app: Application) -> laravel::Result<()> {
    let (token, _) = admin_token(&_app).await?;
    let auth = format!("Bearer {token}");
    let email = format!("new-{}@example.test", app::support::FormatHelper::random_string(8));

    let created = _app
        .post("/api/admin/users/create")
        .header("Authorization", &auth)
        .json(json!({"name": "New User", "email": email, "password": "secret123"}))
        .await;
    created.assert_ok();
    let body: serde_json::Value = created.json();
    assert_eq!(body["code"], json!(201));
    assert_eq!(body["data"]["role"], json!("user"), "the default role");
    let id = body["data"]["id"].as_i64().expect("an id");

    // The password is stored as a bcrypt hash that verifies.
    let stored = User::find(id).await?.expect("user exists");
    assert!(stored.password.starts_with("$2y$"));
    assert!(laravel::hash::check("secret123", &laravel::hash::PasswordHash::from(stored.password.clone())).await);

    let updated = _app
        .put(format!("/api/admin/users/{id}"))
        .header("Authorization", &auth)
        .json(json!({"name": "Renamed", "email": email, "role": "admin"}))
        .await;
    updated.assert_ok();
    let stored = User::find(id).await?.expect("user exists");
    assert_eq!(stored.name, "Renamed");
    assert_eq!(stored.role, UserRole::Admin);

    _app.delete(format!("/api/admin/users/{id}"))
        .header("Authorization", &auth)
        .await
        .assert_ok();
    assert!(User::find(id).await?.is_none());

    Ok(())
}

#[laravel::test]
async fn an_admin_update_clears_the_access_role(_app: Application) -> laravel::Result<()> {
    let (token, _) = admin_token(&_app).await?;
    let auth = format!("Bearer {token}");

    let role = create!(AccessRole {
        name: String::from("Some role"),
        key: format!("some-{}", app::support::FormatHelper::random_string(8)),
        description: None,
        is_active: true,
    })
    .await?;
    let hash = laravel::hash::make("password").await?;
    let user = create!(User {
        name: String::from("Promoted"),
        email: format!("promoted-{}@example.test", app::support::FormatHelper::random_string(8)),
        email_verified_at: None,
        password: String::from(hash.as_str()),
        role: UserRole::User,
        access_role_id: Some(role.id),
        remember_token: None,
    })
    .await?;

    _app.put(format!("/api/admin/users/{}", user.id))
        .header("Authorization", &auth)
        .json(json!({"name": "Promoted", "email": user.email, "role": "admin", "access_role_id": role.id}))
        .await
        .assert_ok();

    let stored = User::find(user.id).await?.expect("user exists");
    assert_eq!(stored.role, UserRole::Admin);
    // An admin has full access, so the sub-role is dropped.
    assert_eq!(stored.access_role_id, None);

    Ok(())
}

#[laravel::test]
async fn a_duplicate_email_is_rejected(_app: Application) -> laravel::Result<()> {
    let (token, admin_id) = admin_token(&_app).await?;
    let admin = User::find(admin_id).await?.expect("admin exists");

    let response = _app
        .post("/api/admin/users/create")
        .header("Authorization", format!("Bearer {token}"))
        .json(json!({"name": "Dup", "email": admin.email, "password": "secret123"}))
        .await;

    response.assert_status(400);
    let body: serde_json::Value = response.json();
    assert_eq!(body["code"], json!(422));

    Ok(())
}

#[laravel::test]
async fn a_user_cannot_delete_itself(_app: Application) -> laravel::Result<()> {
    let (token, admin_id) = admin_token(&_app).await?;

    let response = _app
        .delete(format!("/api/admin/users/{admin_id}"))
        .header("Authorization", format!("Bearer {token}"))
        .await;

    response.assert_status(400);
    let body: serde_json::Value = response.json();
    assert_eq!(body["data"], json!("You cannot delete your own account"));
    assert!(User::find(admin_id).await?.is_some());

    Ok(())
}

#[laravel::test]
async fn a_short_password_is_rejected(_app: Application) -> laravel::Result<()> {
    let (token, _) = admin_token(&_app).await?;

    let response = _app
        .post("/api/admin/users/create")
        .header("Authorization", format!("Bearer {token}"))
        .json(json!({
            "name": "Short",
            "email": format!("short-{}@example.test", app::support::FormatHelper::random_string(8)),
            "password": "short",
        }))
        .await;

    response.assert_status(400);

    Ok(())
}

#[laravel::test]
async fn an_access_role_syncs_its_permissions(_app: Application) -> laravel::Result<()> {
    let (token, _) = admin_token(&_app).await?;
    let auth = format!("Bearer {token}");
    let key = format!("role-{}", app::support::FormatHelper::random_string(8));
    let repository_id = uuid::Uuid::new_v4().to_string();

    let created = _app
        .post("/api/admin/access-roles/create")
        .header("Authorization", &auth)
        .json(json!({
            "name": "Support",
            "key": key,
            "description": "reads orders",
            "permissions": [
                {
                    "resource": "order",
                    "scope": "selected",
                    "can_write": true,
                    "payment_repository_ids": [repository_id],
                },
                {"resource": "dashboard", "scope": "all"}
            ],
        }))
        .await;
    created.assert_ok();
    let body: serde_json::Value = created.json();
    assert_eq!(body["code"], json!(201));
    let id = body["data"]["id"].as_i64().expect("an id");
    let permissions = body["data"]["permissions"].as_array().expect("permissions");
    assert_eq!(permissions.len(), 2);
    let order = permissions
        .iter()
        .find(|permission| permission["resource"] == json!("order"))
        .expect("the order permission");
    assert_eq!(order["scope"], json!("selected"));
    assert_eq!(order["can_write"], json!(true));
    assert_eq!(order["payment_repository_ids"], json!([repository_id]));

    // An update replaces the whole set.
    let updated = _app
        .put(format!("/api/admin/access-roles/{id}"))
        .header("Authorization", &auth)
        .json(json!({
            "name": "Support",
            "key": key,
            "permissions": [{"resource": "uat", "scope": "none"}],
        }))
        .await;
    updated.assert_ok();

    let stored = AccessRolePermission::query()
        .filter(AccessRolePermission::access_role_id.eq(id))
        .get()
        .await?;
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].resource, AccessResource::Uat);
    assert_eq!(stored[0].scope, AccessScope::None);

    Ok(())
}

#[laravel::test]
async fn a_role_assigned_to_users_cannot_be_deleted(_app: Application) -> laravel::Result<()> {
    let (token, _) = admin_token(&_app).await?;
    let role = create!(AccessRole {
        name: String::from("In use"),
        key: format!("in-use-{}", app::support::FormatHelper::random_string(8)),
        description: None,
        is_active: true,
    })
    .await?;
    let hash = laravel::hash::make("password").await?;
    create!(User {
        name: String::from("Holder"),
        email: format!("holder-{}@example.test", app::support::FormatHelper::random_string(8)),
        email_verified_at: None,
        password: String::from(hash.as_str()),
        role: UserRole::User,
        access_role_id: Some(role.id),
        remember_token: None,
    })
    .await?;

    let response = _app
        .delete(format!("/api/admin/access-roles/{}", role.id))
        .header("Authorization", format!("Bearer {token}"))
        .await;

    response.assert_status(400);
    let body: serde_json::Value = response.json();
    assert_eq!(body["data"], json!("Access Role is still assigned to users"));
    assert!(AccessRole::find(role.id).await?.is_some());

    Ok(())
}

#[laravel::test]
async fn a_duplicate_role_key_is_rejected(_app: Application) -> laravel::Result<()> {
    let (token, _) = admin_token(&_app).await?;
    let role = create!(AccessRole {
        name: String::from("Existing"),
        key: format!("existing-{}", app::support::FormatHelper::random_string(8)),
        description: None,
        is_active: true,
    })
    .await?;

    let response = _app
        .post("/api/admin/access-roles/create")
        .header("Authorization", format!("Bearer {token}"))
        .json(json!({"name": "Duplicate", "key": role.key}))
        .await;

    response.assert_status(400);
    let body: serde_json::Value = response.json();
    assert_eq!(body["code"], json!(422));

    Ok(())
}

#[laravel::test]
async fn the_role_options_list_only_active_roles(_app: Application) -> laravel::Result<()> {
    let (token, _) = admin_token(&_app).await?;
    let inactive = create!(AccessRole {
        name: String::from("Inactive"),
        key: format!("inactive-{}", app::support::FormatHelper::random_string(8)),
        description: None,
        is_active: false,
    })
    .await?;

    let response = _app
        .get("/api/admin/access-roles/options")
        .header("Authorization", format!("Bearer {token}"))
        .await;
    response.assert_ok();

    let body: serde_json::Value = response.json();
    let ids: Vec<i64> = body["data"]
        .as_array()
        .map(|rows| rows.iter().filter_map(|row| row["id"].as_i64()).collect())
        .unwrap_or_default();
    assert!(!ids.contains(&inactive.id), "an inactive role is not offered");

    Ok(())
}

#[laravel::test]
async fn a_non_admin_cannot_manage_users(_app: Application) -> laravel::Result<()> {
    let hash = laravel::hash::make("password").await?;
    let user = create!(User {
        name: String::from("Plain"),
        email: format!("plain-{}@example.test", app::support::FormatHelper::random_string(8)),
        email_verified_at: None,
        password: String::from(hash.as_str()),
        role: UserRole::User,
        access_role_id: None,
        remember_token: None,
    })
    .await?;
    let (token, _) = app::services::TokenService::issue_backoffice_token(&user, 60).await?;

    _app.get("/api/admin/users")
        .header("Authorization", format!("Bearer {token}"))
        .await
        .assert_forbidden();

    Ok(())
}

#[laravel::test]
async fn an_admin_order_can_be_read_set_success_and_resent(_app: Application) -> laravel::Result<()> {
    use app::enums::{OrderStatus, PaymentModeType};
    use app::models::{Order, Project};

    let (token, _) = admin_token(&_app).await?;
    let auth = format!("Bearer {token}");

    let project_type = format!("AO{}", app::support::FormatHelper::random_string(8).to_uppercase());
    let project = create!(Project {
        name: String::from("Admin Order"),
        r#type: project_type.clone(),
        key: String::from("key"),
        slug: String::from("xendit"),
        secure: String::from("secure"),
        value: format!("token-{}", app::support::FormatHelper::random_string(20)),
        callback: String::from("https://merchant.invalid/callback"),
    })
    .await?;
    let order = create!(Order {
        id: format!("AO-{}", app::support::FormatHelper::random_string(10)),
        payment_repository_id: None,
        r#type: project_type.clone(),
        reference: format!("{project_type}-1"),
        name: None,
        payment_method: Some(String::from("VA")),
        amount: laravel::numeric::Decimal::from(5000_i64),
        expired_at: None,
        value: None,
        address: None,
        phone: None,
        status: Some(OrderStatus::Pending),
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
    .await?;

    let shown = _app
        .get(format!("/api/admin/orders/{}", order.id))
        .header("Authorization", &auth)
        .await;
    shown.assert_ok();
    let body: serde_json::Value = shown.json();
    assert_eq!(body["data"]["reference"], serde_json::json!(order.reference));

    // A pending order cannot resend a callback.
    let resent = _app
        .post(format!("/api/admin/orders/{}/resend-callback", order.id))
        .header("Authorization", &auth)
        .await;
    resent.assert_status(400);
    let body: serde_json::Value = resent.json();
    assert_eq!(body["data"], serde_json::json!("Only successful orders can resend callback."));

    // Marking it success logs the change and dispatches the callback.
    let marked = _app
        .post(format!("/api/admin/orders/{}/set-success", order.id))
        .header("Authorization", &auth)
        .await;
    marked.assert_ok();
    let stored = Order::find(order.id.clone()).await?.expect("order exists");
    assert_eq!(stored.status, Some(OrderStatus::Success));

    let history = app::models::OrderHistory::query()
        .filter(app::models::OrderHistory::order_id.eq(order.id.clone()))
        .get()
        .await?;
    assert!(history.iter().any(|row| row.source == "SET_SUCCESS_ADMIN"));

    // Now the callback can be resent.
    let resent = _app
        .post(format!("/api/admin/orders/{}/resend-callback", order.id))
        .header("Authorization", &auth)
        .await;
    resent.assert_ok();
    let body: serde_json::Value = resent.json();
    assert_eq!(body["message"], serde_json::json!(format!("Callback resent for {}.", order.reference)));
    assert!(!project.value.is_empty());

    Ok(())
}

#[laravel::test]
async fn an_unknown_admin_order_is_404(_app: Application) -> laravel::Result<()> {
    let (token, _) = admin_token(&_app).await?;

    let response = _app
        .get("/api/admin/orders/DOES-NOT-EXIST")
        .header("Authorization", format!("Bearer {token}"))
        .await;

    response.assert_status(400);
    let body: serde_json::Value = response.json();
    assert_eq!(body["code"], serde_json::json!(404));

    Ok(())
}

#[laravel::test]
async fn the_admin_order_list_and_summary_answer(_app: Application) -> laravel::Result<()> {
    let (token, _) = admin_token(&_app).await?;
    let auth = format!("Bearer {token}");

    let listed = _app.get("/api/admin/orders").header("Authorization", &auth).await;
    listed.assert_ok();
    let body: serde_json::Value = listed.json();
    assert!(body["data"].is_array());

    let summary = _app.get("/api/admin/orders/summary").header("Authorization", &auth).await;
    summary.assert_ok();
    let body: serde_json::Value = summary.json();
    assert!(body["data"]["total_orders"].is_number());

    Ok(())
}

#[laravel::test]
async fn a_merchant_creates_a_payment_for_an_existing_order(_app: Application) -> laravel::Result<()> {
    use app::enums::{OrderStatus, PaymentModeType};
    use app::models::{Order, Project};

    let project_type = format!("CP{}", app::support::FormatHelper::random_string(8).to_uppercase());
    let project = create!(Project {
        name: String::from("Create Payment"),
        r#type: project_type.clone(),
        key: String::from("key"),
        slug: String::from("duitku"),
        secure: String::from("secure"),
        value: format!("token-{}", app::support::FormatHelper::random_string(20)),
        callback: String::from("https://merchant.invalid/callback"),
    })
    .await?;
    let order = create!(Order {
        id: format!("CP-{}", app::support::FormatHelper::random_string(10)),
        payment_repository_id: None,
        r#type: project_type.clone(),
        reference: format!("{project_type}-1"),
        name: None,
        payment_method: Some(String::from("VA")),
        amount: laravel::numeric::Decimal::from(1000_i64),
        expired_at: None,
        value: None,
        address: None,
        phone: None,
        status: Some(OrderStatus::Pending),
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
    .await?;

    // An unknown reference is rejected before reaching the gateway.
    let missing = _app
        .post("/api/payment/createPayment")
        .header("Token", &project.value)
        .json(json!({"reference": "NOPE-1"}))
        .await;
    missing.assert_status(400);
    let body: serde_json::Value = missing.json();
    assert_eq!(body["data"], json!("Order Not Found"));

    // Without a repository configuration, Duitku reports the missing config.
    let found = _app
        .post("/api/payment/createPayment")
        .header("Token", &project.value)
        .json(json!({"reference": order.reference}))
        .await;
    found.assert_status(400);

    Ok(())
}

#[laravel::test]
async fn the_current_user_route_returns_the_account(_app: Application) -> laravel::Result<()> {
    let (token, admin_id) = admin_token(&_app).await?;
    let admin = User::find(admin_id).await?.expect("admin exists");

    let response = _app
        .get("/api/user")
        .header("Authorization", format!("Bearer {token}"))
        .await;
    response.assert_ok();

    let body: serde_json::Value = response.json();
    assert_eq!(body["data"]["id"], json!(admin_id));
    assert_eq!(body["data"]["email"], json!(admin.email));
    assert_eq!(body["data"]["role"], json!("admin"));

    // Without a token the route is closed.
    _app.get("/api/user").await.assert_unauthorized();

    Ok(())
}
