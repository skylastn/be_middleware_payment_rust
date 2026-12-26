//! Payment discovery parity: the public read endpoints the checkout and the
//! backoffice call.
//!
//! Rows are created by the test, so the assertions do not depend on the
//! seeded data of the shared database.

use app::models::{PaymentCategory, PaymentGateway, PaymentMethod};
use laravel::model::create;
use laravel::testing::prelude::*;
use serde_json::json;

async fn seed(_app: &Application, suffix: &str) -> laravel::Result<(PaymentGateway, PaymentCategory, PaymentMethod)> {
    let gateway = create!(PaymentGateway {
        id: uuid::Uuid::new_v4().to_string(),
        key: format!("gw-{suffix}"),
        name: format!("Gateway {suffix}"),
        description: String::from("test gateway"),
    })
    .await?;

    let category = create!(PaymentCategory {
        key: format!("cat-{suffix}"),
        title: format!("Category {suffix}"),
        detail: String::from("test category"),
    })
    .await?;

    let method = create!(PaymentMethod {
        key: format!("method-{suffix}"),
        category_id: Some(category.id),
        payment_gateway_id: Some(gateway.id.clone()),
        image: None,
        name: format!("Method {suffix}"),
        bank_code: Some(String::from("014")),
        is_active: true,
    })
    .await?;

    Ok((gateway, category, method))
}

#[laravel::test]
async fn categories_are_listed_publicly(app: Application) -> laravel::Result<()> {
    let suffix = app::support::FormatHelper::random_string(8);
    let (_gateway, category, _method) = seed(&app, &suffix).await?;

    let response = app.get("/api/payment/getPaymentCategory").await;
    response.assert_ok();

    let body: serde_json::Value = response.json();
    assert_eq!(body["status"], json!(true));
    let rows = body["data"].as_array().expect("data is a list");
    let found = rows
        .iter()
        .find(|row| row["key"] == json!(category.key))
        .expect("the new category is listed");
    assert_eq!(found["title"], json!(category.title));

    Ok(())
}

#[laravel::test]
async fn methods_are_listed_publicly_with_relations(app: Application) -> laravel::Result<()> {
    let suffix = app::support::FormatHelper::random_string(8);
    let (_gateway, category, method) = seed(&app, &suffix).await?;

    let response = app.get("/api/payment/getPaymentMethod").await;
    response.assert_ok();

    let body: serde_json::Value = response.json();
    let rows = body["data"].as_array().expect("data is a list");
    let found = rows
        .iter()
        .find(|row| row["key"] == json!(method.key))
        .expect("the new method is listed");

    assert_eq!(found["name"], json!(method.name));
    assert_eq!(found["is_active"], json!(true));
    assert_eq!(found["bankCode"], json!("014"));
    // The category is eager-loaded, and `type` is its key.
    assert_eq!(found["type"], json!(category.key));
    assert_eq!(found["category"]["id"], json!(category.id));

    Ok(())
}

#[laravel::test]
async fn methods_filter_by_gateway_key(app: Application) -> laravel::Result<()> {
    let suffix = app::support::FormatHelper::random_string(8);
    let (gateway, _category, method) = seed(&app, &suffix).await?;

    let response = app
        .get(format!("/api/payment/getPaymentMethod?payment_gateway_key={}", gateway.key))
        .await;
    response.assert_ok();

    let body: serde_json::Value = response.json();
    let rows = body["data"].as_array().expect("data is a list");
    assert_eq!(rows.len(), 1, "only the seeded method matches");
    assert_eq!(rows[0]["key"], json!(method.key));

    Ok(())
}

#[laravel::test]
async fn methods_filter_by_category_key(app: Application) -> laravel::Result<()> {
    let suffix = app::support::FormatHelper::random_string(8);
    let (_gateway, category, method) = seed(&app, &suffix).await?;

    let response = app
        .get(format!("/api/payment/getPaymentMethod?categoriesKey[]={}", category.key))
        .await;
    response.assert_ok();

    let body: serde_json::Value = response.json();
    let rows = body["data"].as_array().expect("data is a list");
    assert!(
        rows.iter().any(|row| row["key"] == json!(method.key)),
        "the method of the category is listed"
    );

    Ok(())
}

#[laravel::test]
async fn detail_returns_one_method(app: Application) -> laravel::Result<()> {
    let suffix = app::support::FormatHelper::random_string(8);
    let (gateway, _category, method) = seed(&app, &suffix).await?;

    let response = app
        .get(format!(
            "/api/payment/getDetailPaymentMethod?key={}&payment_gateway_key={}",
            method.key, gateway.key
        ))
        .await;
    response.assert_ok();

    let body: serde_json::Value = response.json();
    assert_eq!(body["data"]["key"], json!(method.key));
    assert_eq!(body["data"]["payment_gateway"]["key"], json!(gateway.key));

    Ok(())
}

#[laravel::test]
async fn detail_of_a_missing_method_is_null(app: Application) {
    let response = app
        .get("/api/payment/getDetailPaymentMethod?key=does-not-exist-anywhere")
        .await;

    response.assert_ok();
    let body: serde_json::Value = response.json();
    assert_eq!(body["data"], json!(null));
}

#[laravel::test]
async fn inactive_methods_are_hidden_from_public_detail(app: Application) -> laravel::Result<()> {
    let suffix = app::support::FormatHelper::random_string(8);
    let gateway = create!(PaymentGateway {
        id: uuid::Uuid::new_v4().to_string(),
        key: format!("gw-{suffix}"),
        name: format!("Gateway {suffix}"),
        description: String::from("test gateway"),
    })
    .await?;
    let method = create!(PaymentMethod {
        key: format!("inactive-{suffix}"),
        category_id: None,
        payment_gateway_id: Some(gateway.id.clone()),
        image: None,
        name: String::from("Inactive"),
        bank_code: None,
        is_active: false,
    })
    .await?;

    let response = app
        .get(format!("/api/payment/getDetailPaymentMethod?key={}", method.key))
        .await;
    response.assert_ok();
    let body: serde_json::Value = response.json();
    assert_eq!(body["data"], json!(null), "a guest sees only active methods");

    Ok(())
}

#[laravel::test]
async fn category_show_returns_the_row_or_404(app: Application) -> laravel::Result<()> {
    let suffix = app::support::FormatHelper::random_string(8);
    let (_gateway, category, _method) = seed(&app, &suffix).await?;

    let response = app.get(format!("/api/payment/category/{}", category.id)).await;
    response.assert_ok();
    let body: serde_json::Value = response.json();
    assert_eq!(body["data"]["key"], json!(category.key));

    // The PHP app answers 400 with a 404 code for a missing row.
    let missing = app.get("/api/payment/category/99999999").await;
    missing.assert_status(400);
    let body: serde_json::Value = missing.json();
    assert_eq!(body["code"], json!(404));

    Ok(())
}

/// The method payload keeps the PHP resource's key order and names.
///
/// The order comes from `PaymentMethodResource::toArray`: a field added or
/// renamed here would change what the frontend receives.
#[laravel::test]
async fn the_method_payload_matches_the_php_resource_keys(_app: Application) -> laravel::Result<()> {
    let suffix = app::support::FormatHelper::random_string(8);
    let (gateway, category, method) = seed(&_app, &suffix).await?;
    let view = app::models::response::discovery::PaymentMethodView {
        method,
        category: Some(category),
        gateway: Some(gateway),
    };
    let payload = app::models::response::payment::PaymentMethodResponse::from(view);
    let rendered = serde_json::to_string(&payload).unwrap_or_default();
    let decoded: serde_json::Value = serde_json::from_str(&rendered).unwrap_or_default();

    let keys: Vec<&str> = decoded.as_object().map(|map| map.keys().map(String::as_str).collect()).unwrap_or_default();

    assert_eq!(
        keys,
        [
            "id", "key", "name", "category_id", "type", "payment_gateway_id", "payment_gateway",
            "bankCode", "image", "image_url", "is_active", "category", "created_at", "updated_at",
        ]
    );

    Ok(())
}
