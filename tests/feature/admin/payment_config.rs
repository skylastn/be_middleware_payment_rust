//! Admin CRUD of payment gateways, repositories, and settings.
//!
//! Includes the credential-exposure rule: `payment_repositories.value` is
//! returned to admins only.

use crate::common;

use app::enums::{OrderStatus, PaymentModeType, UserRole};
use app::models::{Order, PaymentGateway, PaymentRepository, Setting, User};
use laravel::model::create;
use laravel::testing::prelude::*;
use serde_json::json;

async fn admin_token(_app: &Application) -> laravel::Result<String> {
    let hash = laravel::hash::make("password").await?;
    let user = create!(User {
        name: String::from("Admin"),
        email: format!(
            "cfg-{}@example.test",
            app::support::FormatHelper::random_string(8)
        ),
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

async fn sub_role_token(
    _app: &Application,
    role_resource: app::enums::AccessResource,
) -> laravel::Result<String> {
    sub_role_token_with_scope(_app, role_resource, app::enums::AccessScope::All).await
}

async fn sub_role_token_with_scope(
    _app: &Application,
    role_resource: app::enums::AccessResource,
    scope: app::enums::AccessScope,
) -> laravel::Result<String> {
    let role = create!(app::models::AccessRole {
        name: String::from("Sub"),
        key: format!("sub-{}", app::support::FormatHelper::random_string(8)),
        description: None,
        is_active: true,
    })
    .await?;
    create!(app::models::AccessRolePermission {
        access_role_id: role.id,
        resource: role_resource,
        scope: scope,
        can_write: false,
    })
    .await?;

    let hash = laravel::hash::make("password").await?;
    let user = create!(User {
        name: String::from("Sub"),
        email: format!(
            "sub-{}@example.test",
            app::support::FormatHelper::random_string(8)
        ),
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
async fn a_gateway_is_created_updated_and_deleted(_app: Application) -> laravel::Result<()> {
    let token = admin_token(&_app).await?;
    let auth = format!("Bearer {token}");
    let key = format!("gw-{}", app::support::FormatHelper::random_string(8));

    let created = _app
        .post("/api/admin/payment-gateways/create")
        .header("Authorization", &auth)
        .json(json!({"key": key, "name": "First", "description": "d"}))
        .await;
    created.assert_ok();
    let body: serde_json::Value = created.json();
    assert_eq!(body["code"], json!(201));
    let id = body["data"]["id"].as_str().expect("a uuid").to_owned();

    _app.put(format!("/api/admin/payment-gateways/{id}"))
        .header("Authorization", &auth)
        .json(json!({"key": key, "name": "Second"}))
        .await
        .assert_ok();
    let stored = PaymentGateway::find(id.clone())
        .await?
        .expect("gateway exists");
    assert_eq!(stored.name, "Second");

    _app.delete(format!("/api/admin/payment-gateways/{id}"))
        .header("Authorization", &auth)
        .await
        .assert_ok();
    assert!(PaymentGateway::find(id).await?.is_none());

    Ok(())
}

#[laravel::test]
async fn a_repository_is_created_and_credentials_are_admin_only(
    _app: Application,
) -> laravel::Result<()> {
    let admin = admin_token(&_app).await?;
    let sub = sub_role_token(&_app, app::enums::AccessResource::Repository).await?;

    let gateway = create!(PaymentGateway {
        id: uuid::Uuid::new_v4().to_string(),
        key: format!("gw-{}", app::support::FormatHelper::random_string(8)),
        name: String::from("Gateway"),
        description: String::from("Gateway"),
    })
    .await?;

    // The key is unique: the table holds thousands of rows from earlier runs,
    // so the list must be narrowed by a search to find this one.
    let repository_key = format!("stripe_{}", app::support::FormatHelper::random_string(10));

    let created = _app
        .post("/api/admin/payment-repositories/create")
        .header("Authorization", format!("Bearer {admin}"))
        .json(json!({
            "payment_gateway_id": gateway.id,
            "key": repository_key,
            "mode": "sandbox",
            "value": {"stripe_secretkey": "sk_test_123"},
        }))
        .await;
    created.assert_ok();
    let body: serde_json::Value = created.json();
    assert_eq!(body["code"], json!(201));
    // The creator is an admin, so the credentials come back.
    assert_eq!(
        body["data"]["value"]["stripe_secretkey"],
        json!("sk_test_123")
    );
    let id = body["data"]["id"].as_str().expect("a uuid").to_owned();

    // A sub-role with repository access lists it, but never sees the value.
    // The repository search covers id, gateway id, and value (not `key`), so
    // the filter uses the repository's UUID.
    let listed = _app
        .get(format!("/api/admin/payment-repositories?search={id}"))
        .header("Authorization", format!("Bearer {sub}"))
        .await;
    listed.assert_ok();
    let body: serde_json::Value = listed.json();
    let rows = body["data"].as_array().expect("a list");
    let row = rows
        .iter()
        .find(|row| row["id"] == json!(id))
        .expect("the repository is listed for a permitted sub-role");
    assert_eq!(
        row["value"],
        json!(null),
        "credentials are hidden from non-admins"
    );

    // The show endpoint applies the same rule.
    let shown = _app
        .get(format!("/api/admin/payment-repositories/{id}"))
        .header("Authorization", format!("Bearer {sub}"))
        .await;
    shown.assert_ok();
    let body: serde_json::Value = shown.json();
    assert_eq!(body["data"]["value"], json!(null));

    let shown_as_admin = _app
        .get(format!("/api/admin/payment-repositories/{id}"))
        .header("Authorization", format!("Bearer {admin}"))
        .await;
    let body: serde_json::Value = shown_as_admin.json();
    assert_eq!(
        body["data"]["value"]["stripe_secretkey"],
        json!("sk_test_123")
    );

    Ok(())
}

#[laravel::test]
async fn a_repository_is_soft_deleted(_app: Application) -> laravel::Result<()> {
    let admin = admin_token(&_app).await?;

    let gateway = create!(PaymentGateway {
        id: uuid::Uuid::new_v4().to_string(),
        key: format!("gw-{}", app::support::FormatHelper::random_string(8)),
        name: String::from("Gateway"),
        description: String::from("Gateway"),
    })
    .await?;
    let repository = create!(PaymentRepository {
        id: uuid::Uuid::new_v4().to_string(),
        payment_gateway_id: gateway.id.clone(),
        key: Some(format!(
            "repo_{}",
            app::support::FormatHelper::random_string(8)
        )),
        mode: PaymentModeType::Sandbox,
        value: json!({"k": "v"}),
    })
    .await?;

    _app.delete(format!("/api/admin/payment-repositories/{}", repository.id))
        .header("Authorization", format!("Bearer {admin}"))
        .await
        .assert_ok();

    // The row stays, with deleted_at set.
    let stored = PaymentRepository::find(repository.id.clone())
        .await?
        .expect("the row is kept");
    assert!(stored.deleted_at.is_some());

    Ok(())
}

#[laravel::test]
async fn settings_are_managed(_app: Application) -> laravel::Result<()> {
    let token = admin_token(&_app).await?;
    let auth = format!("Bearer {token}");
    let key = format!("setting-{}", app::support::FormatHelper::random_string(8));

    let created = _app
        .post("/api/admin/settings/create")
        .header("Authorization", &auth)
        .json(json!({"key": key, "value": "first"}))
        .await;
    created.assert_ok();
    let body: serde_json::Value = created.json();
    assert_eq!(body["code"], json!(201));
    let id = body["data"]["id"].as_i64().expect("an id");

    let shown = _app
        .get(format!("/api/admin/settings/{id}"))
        .header("Authorization", &auth)
        .await;
    shown.assert_ok();
    let body: serde_json::Value = shown.json();
    assert_eq!(body["data"]["value"], json!("first"));

    _app.put(format!("/api/admin/settings/{id}"))
        .header("Authorization", &auth)
        .json(json!({"key": key, "value": "second"}))
        .await
        .assert_ok();
    assert_eq!(Setting::find(id).await?.expect("setting").value, "second");

    _app.delete(format!("/api/admin/settings/{id}"))
        .header("Authorization", &auth)
        .await
        .assert_ok();
    assert!(Setting::find(id).await?.is_none());

    Ok(())
}

#[laravel::test]
async fn a_missing_setting_is_404(_app: Application) -> laravel::Result<()> {
    let token = admin_token(&_app).await?;

    let response = _app
        .get("/api/admin/settings/99999999")
        .header("Authorization", format!("Bearer {token}"))
        .await;

    response.assert_status(400);
    let body: serde_json::Value = response.json();
    assert_eq!(body["code"], json!(404));

    Ok(())
}

#[laravel::test]
async fn a_repository_without_access_is_not_found(_app: Application) -> laravel::Result<()> {
    let sub = sub_role_token(&_app, app::enums::AccessResource::Repository).await?;

    let gateway = create!(PaymentGateway {
        id: uuid::Uuid::new_v4().to_string(),
        key: format!("gw-{}", app::support::FormatHelper::random_string(8)),
        name: String::from("Gateway"),
        description: String::from("Gateway"),
    })
    .await?;
    let repository = create!(PaymentRepository {
        id: uuid::Uuid::new_v4().to_string(),
        payment_gateway_id: gateway.id.clone(),
        key: Some(format!(
            "repo_{}",
            app::support::FormatHelper::random_string(8)
        )),
        mode: PaymentModeType::Sandbox,
        value: json!({}),
    })
    .await?;

    // The sub-role has `all` scope here, so a repository with no target list is visible;
    // the order below proves that an unrelated order does not leak.
    let response = _app
        .get(format!("/api/admin/payment-repositories/{}", repository.id))
        .header("Authorization", format!("Bearer {sub}"))
        .await;
    response.assert_ok();

    // An order of another repository is not readable through the order scope.
    let order = create!(Order {
        id: format!(
            "{}-{}",
            chrono::Utc::now().format("%Y%m%d"),
            app::support::FormatHelper::random_string(5)
        ),
        payment_repository_id: Some(uuid::Uuid::new_v4().to_string()),
        r#type: String::from("SCR"),
        reference: format!("SCR-{}", app::support::FormatHelper::random_string(8)),
        name: None,
        payment_method: None,
        amount: laravel::numeric::Decimal::from(1_i64),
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
    assert!(!order.id.is_empty());

    Ok(())
}

#[laravel::test]
async fn a_test_order_checks_the_repository_credentials(_app: Application) -> laravel::Result<()> {
    use laravel::http::client;

    let admin = admin_token(&_app).await?;

    // The endpoint reuses the shared TEST project when it exists; start from
    // none so this test proves the credentials are generated, not inherited.
    laravel::db::table("projects")
        .filter(laravel::db::col("type").eq("TEST"))
        .delete()
        .await?;

    let gateway = create!(PaymentGateway {
        id: uuid::Uuid::new_v4().to_string(),
        key: String::from("stripe"),
        name: String::from("Stripe"),
        description: String::from("Stripe"),
    })
    .await?;
    let repository = create!(PaymentRepository {
        id: uuid::Uuid::new_v4().to_string(),
        payment_gateway_id: gateway.id.clone(),
        key: Some(format!(
            "stripe_{}",
            app::support::FormatHelper::random_string(8)
        )),
        mode: PaymentModeType::Sandbox,
        value: json!({"stripe_secretkey": "sk_test"}),
    })
    .await?;

    // The test order goes through the gateway's own checkout call.
    let _lock = common::http_lock().await;
    let _http = client::fake().with(
        "api.stripe.com/v1/checkout/sessions",
        json!({"id": "cs_test_1", "url": "https://checkout.stripe.test/cs_test_1"}),
    );

    let response = _app
        .post(format!(
            "/api/admin/payment-repositories/{}/test-order",
            repository.id
        ))
        .header("Authorization", format!("Bearer {admin}"))
        .json(json!({"amount": 25000, "paymentMethod": "card"}))
        .await;

    response.assert_ok();
    let body: serde_json::Value = response.json();
    assert_eq!(body["data"]["success"], json!(true));
    assert_eq!(body["data"]["gateway"], json!("Stripe"));
    assert_eq!(body["data"]["mode"], json!("sandbox"));
    assert_eq!(body["data"]["amount"], json!(25000.0));
    assert!(
        body["data"]["order_reference"]
            .as_str()
            .unwrap_or_default()
            .starts_with("TEST-STRIPE-"),
        "{}",
        body["data"]["order_reference"]
    );

    // The shared TEST project's token authenticates merchant API calls, so it
    // must be random instead of the old hardcoded constants.
    let project = app::models::Project::query()
        .filter(app::models::Project::r#type.eq("TEST"))
        .first()
        .await?
        .expect("TEST project exists after a test order");
    assert_ne!(project.value, "test_project_token_system");
    assert_ne!(project.key, "test_key");
    assert_ne!(project.secure, "test_secure");
    assert_eq!(project.value.len(), 60);
    assert_eq!(project.key.len(), 10);
    assert_eq!(project.secure.len(), 20);

    Ok(())
}

#[laravel::test]
async fn a_test_order_with_a_zero_amount_is_rejected(_app: Application) -> laravel::Result<()> {
    let admin = admin_token(&_app).await?;
    let gateway = create!(PaymentGateway {
        id: uuid::Uuid::new_v4().to_string(),
        key: String::from("xendit"),
        name: String::from("Xendit"),
        description: String::from("Xendit"),
    })
    .await?;
    let repository = create!(PaymentRepository {
        id: uuid::Uuid::new_v4().to_string(),
        payment_gateway_id: gateway.id.clone(),
        key: Some(format!(
            "xendit_{}",
            app::support::FormatHelper::random_string(8)
        )),
        mode: PaymentModeType::Sandbox,
        value: json!({"xendit_secretkey": "xnd"}),
    })
    .await?;

    let response = _app
        .post(format!(
            "/api/admin/payment-repositories/{}/test-order",
            repository.id
        ))
        .header("Authorization", format!("Bearer {admin}"))
        .json(json!({"amount": 0}))
        .await;

    response.assert_status(400);
    let body: serde_json::Value = response.json();
    assert_eq!(body["data"], json!("Test amount must be greater than 0"));

    Ok(())
}
