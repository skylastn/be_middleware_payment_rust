//! Gateway adapter parity for Midtrans and Duitku.
//!
//! Each adapter stores the order with the gateway's URL and value, so the
//! tests check the order row as well as the response.

use crate::common;

use app::enums::{OrderStatus, PaymentModeType};
use app::models::{Order, PaymentGateway, PaymentRepository, Project};
use laravel::http::client;
use laravel::model::create;
use laravel::testing::prelude::*;
use serde_json::json;

async fn project(_app: &Application, project_type: &str, slug: &str) -> laravel::Result<Project> {
    create!(Project {
        name: String::from("Adapter Test"),
        r#type: project_type.to_owned(),
        key: String::from("key"),
        slug: slug.to_owned(),
        secure: String::from("secure"),
        value: format!("token-{}", app::support::FormatHelper::random_string(20)),
        callback: String::from("https://merchant.invalid/callback"),
    })
    .await
}

async fn repository(gateway_key: &str, value: serde_json::Value) -> laravel::Result<PaymentRepository> {
    let gateway = create!(PaymentGateway {
        id: uuid::Uuid::new_v4().to_string(),
        key: gateway_key.to_owned(),
        name: gateway_key.to_owned(),
        description: gateway_key.to_owned(),
    })
    .await?;

    create!(PaymentRepository {
        id: uuid::Uuid::new_v4().to_string(),
        payment_gateway_id: gateway.id.clone(),
        key: Some(format!("{gateway_key}_{}", app::support::FormatHelper::random_string(8))),
        mode: PaymentModeType::Sandbox,
        value,
    })
    .await
}

fn project_type() -> String {
    format!("PT{}", app::support::FormatHelper::random_string(6).to_uppercase())
}

fn latest_order<'a>() -> impl FnOnce(Vec<Order>) -> Option<Order> + 'a {
    |mut rows: Vec<Order>| {
        rows.sort_by_key(|row| std::cmp::Reverse(row.created_at));
        rows.into_iter().next()
    }
}

#[laravel::test]
async fn midtrans_creates_the_snap_transaction(_app: Application) -> laravel::Result<()> {
    let repository = repository(
        "midtrans",
        json!({
            "midtrans_serverkey": "SB-Mid-server-key",
            "midtrans_url": "https://app.sandbox.midtrans.com/snap/v1/transactions",
        }),
    )
    .await?;
    let project_type = project_type();
    let project = project(&_app, &project_type, "midtrans").await?;

    let _lock = common::http_lock().await;
    let _http = client::fake().with(
        "app.sandbox.midtrans.com/*",
        json!({
            "token": "snap-token",
            "redirect_url": "https://app.sandbox.midtrans.com/snap/v4/redirection/snap-token",
            "va_numbers": [{"bank": "bca", "va_number": "1234567890"}],
        }),
    );

    let request = app::models::request::payment::OrderRequest {
        payment_repository_id: Some(repository.id.clone()),
        merchant_order_id: format!("M-{}", app::support::FormatHelper::random_string(8)),
        amount: 25000.0,
        email: Some(String::from("buyer@example.test")),
        first_name: Some(String::from("Test")),
        last_name: Some(String::from("Buyer")),
        ..Default::default()
    };
    let (_order, result) = app::services::payment::gateway::midtrans::create_order(&project, &request).await.unwrap();

    assert_eq!(result.message, "Success Create Order Midtrans");
    assert_eq!(
        result.link.as_deref(),
        Some("https://app.sandbox.midtrans.com/snap/v4/redirection/snap-token")
    );

    let stored = Order::query()
        .filter(Order::r#type.eq(project_type.as_str()))
        .get()
        .await?
        .pop()
        .expect("the order was stored");
    assert_eq!(stored.status, Some(OrderStatus::Pending));
    assert_eq!(stored.value.as_deref(), Some("1234567890"), "the VA number is kept");
    assert_eq!(
        stored.url.as_deref(),
        Some("https://app.sandbox.midtrans.com/snap/v4/redirection/snap-token")
    );

    Ok(())
}

#[laravel::test]
async fn midtrans_rejects_an_incomplete_repository(_app: Application) -> laravel::Result<()> {
    let repository = repository("midtrans", json!({"midtrans_serverkey": "SB-Mid-server-key"})).await?;
    let project_type = project_type();
    let project = project(&_app, &project_type, "midtrans").await?;

    let request = app::models::request::payment::OrderRequest {
        payment_repository_id: Some(repository.id.clone()),
        merchant_order_id: String::from("M-1"),
        amount: 1000.0,
        ..Default::default()
    };
    let error = app::services::payment::gateway::midtrans::create_order(&project, &request)
        .await
        .unwrap_err();

    assert_eq!(error.message, "Midtrans repository configuration is incomplete");

    Ok(())
}

#[laravel::test]
async fn duitku_pop_flow_without_a_payment_method(_app: Application) -> laravel::Result<()> {
    let repository = repository("duitku", json!({"duitku_mk": "api-key", "duitku_mc": "merchant"})).await?;
    let project_type = project_type();
    let project = project(&_app, &project_type, "duitku").await?;

    let _lock = common::http_lock().await;
    let _http = client::fake().with(
        "api-sandbox.duitku.com/*",
        json!({
            "paymentUrl": "https://sandbox.duitku.com/payment",
            "reference": "D123",
            "qrString": "00020101021226",
        }),
    );

    let request = app::models::request::payment::OrderRequest {
        payment_repository_id: Some(repository.id.clone()),
        merchant_order_id: format!("M-{}", app::support::FormatHelper::random_string(8)),
        amount: 10000.0,
        product_details: Some(String::from("Test order")),
        ..Default::default()
    };
    let (_order, result) = app::services::payment::gateway::duitku::create_order(&project, &request).await.unwrap();

    assert_eq!(result.message, "Success Create Order Duitku");
    assert_eq!(result.link.as_deref(), Some("https://sandbox.duitku.com/payment"));

    let stored = Order::query()
        .filter(Order::r#type.eq(project_type.as_str()))
        .get()
        .await?
        .pop()
        .expect("the order was stored");
    assert_eq!(stored.value.as_deref(), Some("00020101021226"), "the QR string is kept");
    assert!(stored.expired_at.is_some());
    assert_eq!(stored.status, Some(OrderStatus::Pending));

    Ok(())
}

#[laravel::test]
async fn duitku_v2_flow_with_a_payment_method(_app: Application) -> laravel::Result<()> {
    let repository = repository("duitku", json!({"duitku_mk": "api-key", "duitku_mc": "merchant"})).await?;
    let project_type = project_type();
    let project = project(&_app, &project_type, "duitku").await?;

    let _lock = common::http_lock().await;
    let _http = client::fake().with(
        "sandbox.duitku.com/*",
        json!({
            "paymentUrl": "https://sandbox.duitku.com/payment-v2",
            "vaNumber": "8808123456",
            "reference": "D456",
        }),
    );

    let request = app::models::request::payment::OrderRequest {
        payment_repository_id: Some(repository.id.clone()),
        merchant_order_id: format!("M-{}", app::support::FormatHelper::random_string(8)),
        amount: 15000.0,
        payment_method: Some(String::from("BCAVA")),
        ..Default::default()
    };
    let (_order, result) = app::services::payment::gateway::duitku::create_order(&project, &request).await.unwrap();

    assert_eq!(result.link.as_deref(), Some("https://sandbox.duitku.com/payment-v2"));

    let stored = Order::query()
        .filter(Order::r#type.eq(project_type.as_str()))
        .get()
        .await?
        .pop()
        .expect("the order was stored");
    assert_eq!(stored.value.as_deref(), Some("8808123456"));
    assert_eq!(stored.payment_method.as_deref(), Some("BCAVA"));
    let req_json: serde_json::Value = serde_json::from_str(stored.request.as_deref().unwrap()).unwrap();
    assert_eq!(req_json["paymentAmount"], json!(15000));
    assert_eq!(req_json["itemDetails"][0]["price"], json!(15000));
    assert_eq!(req_json["itemDetails"][0]["name"], json!("Payment"));

    Ok(())
}

#[laravel::test]
async fn duitku_rejects_a_gateway_error(_app: Application) -> laravel::Result<()> {
    let repository = repository("duitku", json!({"duitku_mk": "api-key", "duitku_mc": "merchant"})).await?;
    let project_type = project_type();
    let project = project(&_app, &project_type, "duitku").await?;

    let _lock = common::http_lock().await;
    let _http = client::fake().with(
        "api-sandbox.duitku.com/*",
        client::response().status(400).json(json!({"Message": "Invalid signature"})),
    );

    let request = app::models::request::payment::OrderRequest {
        payment_repository_id: Some(repository.id.clone()),
        merchant_order_id: String::from("M-ERROR"),
        amount: 1000.0,
        ..Default::default()
    };
    let error = app::services::payment::gateway::duitku::create_order(&project, &request)
        .await
        .unwrap_err();

    assert!(error.message.contains("Duitku Error"), "{}", error.message);

    Ok(())
}

#[laravel::test]
async fn the_strategy_router_dispatches_by_slug(_app: Application) -> laravel::Result<()> {
    let project_type = project_type();
    let project = project(&_app, &project_type, "bank_agi").await?;

    // Every slug now has an adapter: Bank AGI validates its request before it
    // reaches the bank, so a missing payment method is reported by its own rules.
    let error = app::services::payment::gateway::create_order(
        app::enums::ProjectSlug::BankAgi,
        &project,
        &json!({"merchantOrderId": "M-1", "paymentAmount": 100}),
    )
    .await
    .unwrap_err();

    assert_eq!(error.message, "The payment method field is required.");

    Ok(())
}

/// Keep the helper meaningful for future assertions.
#[allow(dead_code)]
fn _marker() -> impl FnOnce(Vec<Order>) -> Option<Order> {
    latest_order()
}
