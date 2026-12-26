//! Midtrans notification parity.
//!
//! Midtrans signs `sha512(order_id + status_code + gross_amount + server_key)`,
//! and the callback then fetches the authoritative status from Midtrans's API.
//! The outbound call is faked, so the tests never reach the network.

use crate::common;

use app::enums::{OrderStatus, PaymentModeType};
use app::models::{Order, PaymentGateway, PaymentMethod, PaymentRepository, Project};
use laravel::http::client;
use laravel::model::create;
use laravel::testing::prelude::*;
use serde_json::json;

const SERVER_KEY: &str = "SB-Mid-server-test";

async fn fixture(_app: &Application) -> laravel::Result<PaymentRepository> {
    let gateway = create!(PaymentGateway {
        id: uuid::Uuid::new_v4().to_string(),
        key: String::from("midtrans"),
        name: String::from("Midtrans"),
        description: String::from("Midtrans"),
    })
    .await?;

    let repository = create!(PaymentRepository {
        id: uuid::Uuid::new_v4().to_string(),
        payment_gateway_id: gateway.id.clone(),
        key: Some(format!("midtrans_{}", app::support::FormatHelper::random_string(8))),
        mode: PaymentModeType::Sandbox,
        value: json!({"midtrans_serverkey": SERVER_KEY}),
    })
    .await?;

    create!(Project {
        name: String::from("Midtrans Test"),
        r#type: String::from("MID"),
        key: String::from("key"),
        slug: String::from("midtrans"),
        secure: String::from("secure"),
        value: format!("token-{}", app::support::FormatHelper::random_string(8)),
        callback: String::from("https://merchant.invalid/callback"),
    })
    .await?;

    Ok(repository)
}

async fn pending_order_for(reference: &str, repository_id: Option<String>) -> laravel::Result<Order> {
    create!(Order {
        id: format!("{}-{}", chrono::Utc::now().format("%Y%m%d"), app::support::FormatHelper::random_string(5)),
        payment_repository_id: repository_id,
        r#type: String::from("MID"),
        reference: reference.to_owned(),
        name: None,
        payment_method: None,
        amount: laravel::numeric::Decimal::from(25_000_i64),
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
    .await
}

fn signature(order_id: &str, status_code: &str, gross_amount: &str, server_key: &str) -> String {
    use sha2::Digest as _;

    hex::encode(sha2::Sha512::digest(
        format!("{order_id}{status_code}{gross_amount}{server_key}").as_bytes(),
    ))
}

fn notification(order_id: &str, transaction_status: &str) -> serde_json::Value {
    let status_code = "200";
    let gross_amount = "25000.00";

    json!({
        "order_id": order_id,
        "status_code": status_code,
        "gross_amount": gross_amount,
        "signature_key": signature(order_id, status_code, gross_amount, SERVER_KEY),
        "transaction_status": transaction_status,
        "payment_type": "bank_transfer",
        "bank": "bca",
        "fraud_status": "accept",
    })
}

/// A fake Midtrans status API answering with `transaction_status`.
///
/// The returned handle must stay alive for the fake to stay installed.
fn fake_status_api(transaction_status: &str) -> client::HttpFake {
    client::fake().with(
        "api.sandbox.midtrans.com/*",
        json!({
            "status_code": "200",
            "transaction_status": transaction_status,
            "payment_type": "bank_transfer",
            "order_id": "MID-ORDER",
            "fraud_status": "accept",
        }),
    )
}

#[laravel::test]
async fn settlement_marks_the_order_success(_app: Application) -> laravel::Result<()> {
    let repository = fixture(&_app).await?;
    let _lock = common::http_lock().await;
    let _http = fake_status_api("settlement");

    let reference = format!("MID-{}", app::support::FormatHelper::random_string(8));
    let order = pending_order_for(&reference, Some(repository.id.clone())).await?;

    create!(PaymentMethod {
        key: String::from("bca"),
        category_id: None,
        payment_gateway_id: None,
        image: None,
        name: String::from("BCA VA"),
        bank_code: Some(String::from("bca")),
        is_active: true,
    })
    .await?;

    let response = _app
        .post("/api/callback/midtrans")
        .json(notification(&reference, "settlement"))
        .await;

    response.assert_ok();

    let fresh = Order::find(order.id.clone()).await?.expect("order still exists");
    assert_eq!(fresh.status, Some(OrderStatus::Success));
    assert_eq!(fresh.payment_method.as_deref(), Some("bca"));

    Ok(())
}

#[laravel::test]
async fn an_invalid_signature_is_rejected(_app: Application) -> laravel::Result<()> {
    let repository = fixture(&_app).await?;
    let _lock = common::http_lock().await;
    let _http = fake_status_api("settlement");

    let reference = format!("MID-{}", app::support::FormatHelper::random_string(8));
    let order = pending_order_for(&reference, Some(repository.id.clone())).await?;

    let mut body = notification(&reference, "settlement");
    body["signature_key"] = json!("not-a-valid-signature");

    let response = _app.post("/api/callback/midtrans").json(body).await;
    response.assert_status(400);

    let fresh = Order::find(order.id.clone()).await?.expect("order still exists");
    assert_eq!(fresh.status, Some(OrderStatus::Pending));

    Ok(())
}

#[laravel::test]
async fn a_pending_transaction_does_not_mark_the_order_success(_app: Application) -> laravel::Result<()> {
    let repository = fixture(&_app).await?;
    let _lock = common::http_lock().await;
    let _http = fake_status_api("pending");

    let reference = format!("MID-{}", app::support::FormatHelper::random_string(8));
    let order = pending_order_for(&reference, Some(repository.id.clone())).await?;

    let response = _app
        .post("/api/callback/midtrans")
        .json(notification(&reference, "pending"))
        .await;
    response.assert_status(400);

    let fresh = Order::find(order.id.clone()).await?.expect("order still exists");
    assert_eq!(fresh.status, Some(OrderStatus::Pending));

    Ok(())
}

#[laravel::test]
async fn an_unknown_order_is_rejected(_app: Application) -> laravel::Result<()> {
    let _repository = fixture(&_app).await?;
    let _lock = common::http_lock().await;
    let _http = fake_status_api("settlement");

    let reference = format!("MID-{}", app::support::FormatHelper::random_string(8));
    let response = _app
        .post("/api/callback/midtrans")
        .json(notification(&reference, "settlement"))
        .await;

    response.assert_status(400);

    Ok(())
}

#[laravel::test]
async fn a_missing_server_key_rejects_the_callback(_app: Application) -> laravel::Result<()> {
    let gateway = create!(PaymentGateway {
        id: uuid::Uuid::new_v4().to_string(),
        key: String::from("midtrans"),
        name: String::from("Midtrans"),
        description: String::from("Midtrans"),
    })
    .await?;
    let repository = create!(PaymentRepository {
        id: uuid::Uuid::new_v4().to_string(),
        payment_gateway_id: gateway.id.clone(),
        key: Some(format!("midtrans_{}", app::support::FormatHelper::random_string(8))),
        mode: PaymentModeType::Sandbox,
        value: json!({"midtrans_serverkey": ""}),
    })
    .await?;
    let _lock = common::http_lock().await;
    let _http = fake_status_api("settlement");

    let reference = format!("MID-{}", app::support::FormatHelper::random_string(8));
    let order = pending_order_for(&reference, Some(repository.id.clone())).await?;

    let response = _app
        .post("/api/callback/midtrans")
        .json(notification(&reference, "settlement"))
        .await;
    response.assert_status(400);

    let fresh = Order::find(order.id.clone()).await?.expect("order still exists");
    assert_eq!(fresh.status, Some(OrderStatus::Pending));

    Ok(())
}
