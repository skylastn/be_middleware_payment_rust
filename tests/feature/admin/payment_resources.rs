//! Admin CRUD of payment categories and methods.

use app::enums::{AccessResource, AccessScope, UserRole};
use app::models::{AccessRole, AccessRolePermission, PaymentCategory, PaymentGateway, PaymentMethod, User};
use laravel::model::create;
use laravel::testing::prelude::*;
use serde_json::json;

async fn admin_token(_app: &Application) -> laravel::Result<String> {
    let hash = laravel::hash::make("password").await?;
    let user = create!(User {
        name: String::from("Admin"),
        email: format!("admin-{}@example.test", app::support::FormatHelper::random_string(8)),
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

async fn gateway() -> laravel::Result<PaymentGateway> {
    create!(PaymentGateway {
        id: uuid::Uuid::new_v4().to_string(),
        key: format!("gw-{}", app::support::FormatHelper::random_string(8)),
        name: String::from("Gateway"),
        description: String::from("Gateway"),
    })
    .await
}

#[laravel::test]
async fn a_category_is_created_updated_and_deleted(_app: Application) -> laravel::Result<()> {
    let token = admin_token(&_app).await?;
    let auth = format!("Bearer {token}");
    let key = format!("cat-{}", app::support::FormatHelper::random_string(8));

    let created = _app
        .post("/api/admin/payment-categories/create")
        .header("Authorization", &auth)
        .json(json!({"key": key, "title": "First", "detail": "d"}))
        .await;
    created.assert_ok();
    let body: serde_json::Value = created.json();
    assert_eq!(body["code"], json!(201));
    let id = body["data"]["id"].as_i64().expect("the new id");

    let updated = _app
        .put(format!("/api/admin/payment-categories/{id}"))
        .header("Authorization", &auth)
        .json(json!({"key": key, "title": "Second", "detail": "x"}))
        .await;
    updated.assert_ok();
    let stored = PaymentCategory::find(id).await?.expect("category exists");
    assert_eq!(stored.title, "Second");

    let deleted = _app
        .delete(format!("/api/admin/payment-categories/{id}"))
        .header("Authorization", &auth)
        .await;
    deleted.assert_ok();
    assert!(PaymentCategory::find(id).await?.is_none());

    Ok(())
}

#[laravel::test]
async fn a_category_update_of_a_missing_row_is_404(_app: Application) -> laravel::Result<()> {
    let token = admin_token(&_app).await?;

    let response = _app
        .put("/api/admin/payment-categories/99999999")
        .header("Authorization", format!("Bearer {token}"))
        .json(json!({"key": "k", "title": "t"}))
        .await;

    response.assert_status(400);
    let body: serde_json::Value = response.json();
    assert_eq!(body["code"], json!(404));

    Ok(())
}

#[laravel::test]
async fn an_invalid_category_body_is_rejected(_app: Application) -> laravel::Result<()> {
    let token = admin_token(&_app).await?;

    let response = _app
        .post("/api/admin/payment-categories/create")
        .header("Authorization", format!("Bearer {token}"))
        .json(json!({"title": "no key"}))
        .await;

    response.assert_status(400);
    let body: serde_json::Value = response.json();
    assert_eq!(body["code"], json!(422));

    Ok(())
}

#[laravel::test]
async fn a_method_is_created_toggled_and_deleted(_app: Application) -> laravel::Result<()> {
    let token = admin_token(&_app).await?;
    let auth = format!("Bearer {token}");
    let gateway = gateway().await?;
    let key = format!("method-{}", app::support::FormatHelper::random_string(8));

    let created = _app
        .post("/api/admin/payment-methods/create")
        .header("Authorization", &auth)
        .json(json!({
            "key": key,
            "name": "First method",
            "payment_gateway_id": gateway.id,
            "bankCode": "014",
            "is_active": true,
        }))
        .await;
    created.assert_ok();
    let body: serde_json::Value = created.json();
    assert_eq!(body["code"], json!(201));
    assert_eq!(body["data"]["bankCode"], json!("014"));
    let id = body["data"]["id"].as_i64().expect("the new id");

    let toggled = _app
        .post(format!("/api/admin/payment-methods/{id}/toggle"))
        .header("Authorization", &auth)
        .json(json!({}))
        .await;
    toggled.assert_ok();
    let stored = PaymentMethod::find(id).await?.expect("method exists");
    assert!(!stored.is_active, "toggle flips the flag");

    let deleted = _app
        .delete(format!("/api/admin/payment-methods/{id}"))
        .header("Authorization", &auth)
        .await;
    deleted.assert_ok();
    assert!(PaymentMethod::find(id).await?.is_none());

    Ok(())
}

#[laravel::test]
async fn a_method_with_an_unknown_gateway_is_rejected(_app: Application) -> laravel::Result<()> {
    let token = admin_token(&_app).await?;

    let response = _app
        .post("/api/admin/payment-methods/create")
        .header("Authorization", format!("Bearer {token}"))
        .json(json!({
            "key": "k",
            "name": "n",
            "payment_gateway_id": uuid::Uuid::new_v4().to_string(),
        }))
        .await;

    response.assert_status(400);
    let body: serde_json::Value = response.json();
    assert_eq!(body["code"], json!(422));

    Ok(())
}

#[laravel::test]
async fn a_sub_role_without_access_is_forbidden(_app: Application) -> laravel::Result<()> {
    let role = create!(AccessRole {
        name: String::from("Limited"),
        key: format!("limited-{}", app::support::FormatHelper::random_string(8)),
        description: None,
        is_active: true,
    })
    .await?;
    create!(AccessRolePermission {
        access_role_id: role.id,
        resource: AccessResource::PaymentCategory,
        scope: AccessScope::None,
        can_write: false,
    })
    .await?;

    let hash = laravel::hash::make("password").await?;
    let user = create!(User {
        name: String::from("Sub"),
        email: format!("sub-{}@example.test", app::support::FormatHelper::random_string(8)),
        email_verified_at: None,
        password: String::from(hash.as_str()),
        role: UserRole::User,
        access_role_id: Some(role.id),
        remember_token: None,
    })
    .await?;
    let (token, _) = app::services::TokenService::issue_backoffice_token(&user, 60).await?;

    let response = _app
        .get("/api/admin/payment-categories")
        .header("Authorization", format!("Bearer {token}"))
        .await;

    response.assert_forbidden();

    Ok(())
}

#[laravel::test]
async fn a_writer_sub_role_is_still_denied_admin_only_mutations(_app: Application) -> laravel::Result<()> {
    // PHP wires `access:payment_category` on the resource and an extra `admin`
    // middleware on every mutation. `can_write` does not bypass the admin gate:
    // AccessMiddlewareRoutingTest::test_non_admin_with_repository_access_can_read_but_not_admin_only_writes
    // asserts the same for payment methods and repositories.
    let role = create!(AccessRole {
        name: String::from("Writer"),
        key: format!("writer-{}", app::support::FormatHelper::random_string(8)),
        description: None,
        is_active: true,
    })
    .await?;
    create!(AccessRolePermission {
        access_role_id: role.id,
        resource: AccessResource::PaymentCategory,
        scope: AccessScope::All,
        can_write: true,
    })
    .await?;

    let hash = laravel::hash::make("password").await?;
    let user = create!(User {
        name: String::from("Writer"),
        email: format!("writer-{}@example.test", app::support::FormatHelper::random_string(8)),
        email_verified_at: None,
        password: String::from(hash.as_str()),
        role: UserRole::User,
        access_role_id: Some(role.id),
        remember_token: None,
    })
    .await?;
    let (token, _) = app::services::TokenService::issue_backoffice_token(&user, 60).await?;

    // Reading stays allowed for the scoped sub-role.
    let read = _app
        .get("/api/admin/payment-categories")
        .header("Authorization", format!("Bearer {token}"))
        .await;
    read.assert_ok();

    let response = _app
        .post("/api/admin/payment-categories/create")
        .header("Authorization", format!("Bearer {token}"))
        .json(json!({"key": format!("w-{}", app::support::FormatHelper::random_string(8)), "title": "Writer"}))
        .await;

    response.assert_forbidden();

    Ok(())
}

#[laravel::test]
async fn a_category_and_method_can_be_shown_by_id(_app: Application) -> laravel::Result<()> {
    let token = admin_token(&_app).await?;
    let auth = format!("Bearer {token}");

    let suffix = app::support::FormatHelper::random_string(8);
    let category = laravel::model::create!(app::models::PaymentCategory {
        key: format!("show-{suffix}"),
        title: String::from("Shown"),
        detail: String::from("Detail"),
    })
    .await?;
    let gateway = gateway().await?;
    let method = laravel::model::create!(app::models::PaymentMethod {
        key: format!("show-m-{suffix}"),
        category_id: Some(category.id),
        payment_gateway_id: Some(gateway.id),
        image: None,
        name: String::from("Shown method"),
        bank_code: Some(String::from("014")),
        is_active: true,
    })
    .await?;

    let category_response = _app
        .get(format!("/api/admin/payment-categories/{}", category.id))
        .header("Authorization", &auth)
        .await;
    category_response.assert_ok();
    let body: serde_json::Value = category_response.json();
    assert_eq!(body["data"]["key"], serde_json::json!(category.key));

    let method_response = _app
        .get(format!("/api/admin/payment-methods/{}", method.id))
        .header("Authorization", &auth)
        .await;
    method_response.assert_ok();
    let body: serde_json::Value = method_response.json();
    assert_eq!(body["data"]["key"], serde_json::json!(method.key));
    assert_eq!(body["data"]["bankCode"], serde_json::json!("014"));

    let missing = _app
        .get("/api/admin/payment-categories/99999999")
        .header("Authorization", &auth)
        .await;
    missing.assert_status(400);
    let body: serde_json::Value = missing.json();
    assert_eq!(body["code"], serde_json::json!(404));

    Ok(())
}

/// PHP's `getPaymentMethod` paginates the filtered query, so `total` is the
/// number of matching rows, not every payment method.
#[laravel::test]
async fn the_admin_method_list_total_follows_the_filters(_app: Application) -> laravel::Result<()> {
    let token = admin_token(&_app).await?;
    let auth = format!("Bearer {token}");
    let gateway = gateway().await?;
    let suffix = app::support::FormatHelper::random_string(8);

    for index in 0..2 {
        create!(PaymentMethod {
            key: format!("total-{suffix}-{index}"),
            category_id: None,
            payment_gateway_id: Some(gateway.id.clone()),
            image: None,
            name: format!("Total {suffix} {index}"),
            bank_code: None,
            is_active: true,
        })
        .await?;
    }

    let response = _app
        .get(format!("/api/admin/payment-methods?payment_gateway_id={}", gateway.id))
        .header("Authorization", &auth)
        .await;
    response.assert_ok();
    let body: serde_json::Value = response.json();

    assert_eq!(body["total"], json!(2), "the filtered total, not every method");
    assert_eq!(body["data"].as_array().map(Vec::len), Some(2));

    Ok(())
}

/// `toggle` answers with PHP's activated/deactivated message.
#[laravel::test]
async fn the_toggle_message_says_which_way_it_went(_app: Application) -> laravel::Result<()> {
    let token = admin_token(&_app).await?;
    let auth = format!("Bearer {token}");
    let gateway = gateway().await?;

    let method = create!(PaymentMethod {
        key: format!("toggle-msg-{}", app::support::FormatHelper::random_string(8)),
        category_id: None,
        payment_gateway_id: Some(gateway.id),
        image: None,
        name: String::from("Toggle message"),
        bank_code: None,
        is_active: true,
    })
    .await?;

    let off = _app
        .post(format!("/api/admin/payment-methods/{}/toggle", method.id))
        .header("Authorization", &auth)
        .json(json!({}))
        .await;
    off.assert_ok();
    assert_eq!(off.json()["message"], json!("Payment method deactivated"));

    let on = _app
        .post(format!("/api/admin/payment-methods/{}/toggle", method.id))
        .header("Authorization", &auth)
        .json(json!({"is_active": true}))
        .await;
    on.assert_ok();
    assert_eq!(on.json()["message"], json!("Payment method activated"));

    Ok(())
}

/// PHP's `$request->boolean('is_active')` accepts "1"/"true"/"on"/"yes", not
/// just JSON booleans.
#[laravel::test]
async fn the_toggle_reads_php_style_boolean_strings(_app: Application) -> laravel::Result<()> {
    let token = admin_token(&_app).await?;
    let auth = format!("Bearer {token}");
    let gateway = gateway().await?;

    let method = create!(PaymentMethod {
        key: format!("toggle-str-{}", app::support::FormatHelper::random_string(8)),
        category_id: None,
        payment_gateway_id: Some(gateway.id),
        image: None,
        name: String::from("Toggle strings"),
        bank_code: None,
        is_active: true,
    })
    .await?;

    let off = _app
        .post(format!("/api/admin/payment-methods/{}/toggle", method.id))
        .header("Authorization", &auth)
        .json(json!({"is_active": "false"}))
        .await;
    off.assert_ok();
    assert!(!PaymentMethod::find(method.id).await?.expect("exists").is_active);

    let on = _app
        .post(format!("/api/admin/payment-methods/{}/toggle?is_active=yes", method.id))
        .header("Authorization", &auth)
        .json(json!({}))
        .await;
    on.assert_ok();
    assert!(PaymentMethod::find(method.id).await?.expect("exists").is_active);

    Ok(())
}
