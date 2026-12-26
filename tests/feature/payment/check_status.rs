//! `GET /api/order/checkOrderStatus`: gateway inquiry plus normalization.

use crate::common;

use app::enums::{OrderStatus, PaymentModeType};
use app::models::{Order, PaymentGateway, PaymentRepository, Project};
use laravel::http::client;
use laravel::model::create;
use laravel::testing::prelude::*;
use serde_json::json;

async fn project(_app: &Application, project_type: &str, slug: &str) -> laravel::Result<Project> {
    create!(Project {
        name: String::from("Status Test"),
        r#type: project_type.to_owned(),
        key: String::from("key"),
        slug: slug.to_owned(),
        secure: String::from("secure"),
        value: format!("token-{}", app::support::FormatHelper::random_string(20)),
        callback: String::from("https://merchant.invalid/callback"),
    })
    .await
}

async fn repository(gateway_key: &str, value: serde_json::Value, mode: PaymentModeType) -> laravel::Result<PaymentRepository> {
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
        mode,
        value,
    })
    .await
}

async fn order(project_type: &str, repository_id: String, response: Option<serde_json::Value>) -> laravel::Result<Order> {
    create!(Order {
        id: format!("{}-{}", chrono::Utc::now().format("%Y%m%d"), app::support::FormatHelper::random_string(5)),
        payment_repository_id: Some(repository_id),
        r#type: project_type.to_owned(),
        reference: format!("{project_type}-{}", app::support::FormatHelper::random_string(10)),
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
        response: response.map(|value| value.to_string()),
        callback: None,
        url: None,
        return_url: None,
        notes: None,
        gateway_reference: None,
        gateway_bill_number: None,
    })
    .await
}

fn project_type() -> String {
    format!("ST{}", app::support::FormatHelper::random_string(6).to_uppercase())
}

#[laravel::test]
async fn xendit_status_is_normalized(_app: Application) -> laravel::Result<()> {
    let project_type = project_type();
    let project = project(&_app, &project_type, "xendit").await?;
    let repository = repository(
        "xendit",
        json!({"xendit_secretkey": "xnd_development"}),
        PaymentModeType::Sandbox,
    )
    .await?;
    let order = order(&project_type, repository.id.clone(), Some(json!({"id": "inv_123"}))).await?;

    let _lock = common::http_lock().await;
    let _http = client::fake().with(
        "api.xendit.co/v2/invoices/inv_123",
        json!({"id": "inv_123", "status": "PAID", "amount": 1000, "payment_channel": "BCA"}),
    );

    let response = _app
        .get(format!("/api/order/checkOrderStatus?reference={}", order.reference))
        .header("Token", &project.value)
        .await;

    response.assert_ok();
    let body: serde_json::Value = response.json();
    assert_eq!(body["data"]["gateway"], json!("xendit"));
    assert_eq!(body["data"]["status"], json!("SUCCESS"));
    assert_eq!(body["data"]["gateway_status"], json!("PAID"));
    assert_eq!(body["data"]["payment_method"], json!("BCA"));
    assert_eq!(body["data"]["gateway_reference"], json!("inv_123"));

    Ok(())
}

#[laravel::test]
async fn duitku_status_is_normalized(_app: Application) -> laravel::Result<()> {
    let project_type = project_type();
    let project = project(&_app, &project_type, "duitku").await?;
    let repository = repository(
        "duitku",
        json!({"duitku_mk": "api-key", "duitku_mc": "merchant"}),
        PaymentModeType::Sandbox,
    )
    .await?;
    let order = order(&project_type, repository.id.clone(), None).await?;

    let _lock = common::http_lock().await;
    let _http = client::fake().with(
        "api-sandbox.duitku.com/*",
        json!({"statusCode": "00", "amount": "1000", "reference": "D-1"}),
    );

    let response = _app
        .get(format!("/api/order/checkOrderStatus?reference={}", order.reference))
        .header("Token", &project.value)
        .await;

    response.assert_ok();
    let body: serde_json::Value = response.json();
    assert_eq!(body["data"]["gateway"], json!("duitku"));
    assert_eq!(body["data"]["status"], json!("SUCCESS"));
    assert_eq!(body["data"]["gateway_reference"], json!("D-1"));

    Ok(())
}

#[laravel::test]
async fn midtrans_status_is_normalized(_app: Application) -> laravel::Result<()> {
    let project_type = project_type();
    let project = project(&_app, &project_type, "midtrans").await?;
    let repository = repository(
        "midtrans",
        json!({"midtrans_serverkey": "SB-Mid-server-key"}),
        PaymentModeType::Sandbox,
    )
    .await?;
    let order = order(&project_type, repository.id.clone(), None).await?;

    let _lock = common::http_lock().await;
    let _http = client::fake().with(
        "api.sandbox.midtrans.com/*",
        json!({
            "status_code": "200",
            "transaction_status": "settlement",
            "payment_type": "bank_transfer",
            "gross_amount": "1000.00",
            "transaction_id": "tx-1"
        }),
    );

    let response = _app
        .get(format!("/api/order/checkOrderStatus?reference={}", order.reference))
        .header("Token", &project.value)
        .await;

    response.assert_ok();
    let body: serde_json::Value = response.json();
    assert_eq!(body["data"]["status"], json!("SUCCESS"));
    assert_eq!(body["data"]["gateway_status"], json!("settlement"));
    assert_eq!(body["data"]["gateway_reference"], json!("tx-1"));

    Ok(())
}

#[laravel::test]
async fn stripe_checkout_session_status_is_normalized(_app: Application) -> laravel::Result<()> {
    let project_type = project_type();
    let project = project(&_app, &project_type, "stripe").await?;
    let repository = repository(
        "stripe",
        json!({"stripe_secretkey": "sk_test_123"}),
        PaymentModeType::Sandbox,
    )
    .await?;
    let order = order(
        &project_type,
        repository.id.clone(),
        Some(json!({"object": "checkout.session", "id": "cs_test_123"})),
    )
    .await?;

    let _lock = common::http_lock().await;
    let _http = client::fake().with(
        "api.stripe.com/v1/checkout/sessions/cs_test_123*",
        json!({
            "id": "cs_test_123",
            "object": "checkout.session",
            "status": "complete",
            "payment_status": "paid",
            "currency": "myr",
            "amount_total": 100000,
            "payment_method_types": ["card"],
            "created": 1735689600
        }),
    );

    let response = _app
        .get(format!("/api/order/checkOrderStatus?reference={}", order.reference))
        .header("Token", &project.value)
        .await;

    response.assert_ok();
    let body: serde_json::Value = response.json();
    assert_eq!(body["data"]["gateway"], json!("stripe"));
    assert_eq!(body["data"]["status"], json!("SUCCESS"));
    assert_eq!(body["data"]["gateway_status"], json!("paid"));
    assert_eq!(body["data"]["currency"], json!("MYR"));
    assert_eq!(body["data"]["amount"], json!(1000.0));

    Ok(())
}

#[laravel::test]
async fn an_unsupported_gateway_is_rejected(_app: Application) -> laravel::Result<()> {
    let project_type = project_type();
    let project = project(&_app, &project_type, "spnpay").await?;
    let repository = repository("spnpay", json!({"spnpay_secretkey": "sk"}), PaymentModeType::Sandbox).await?;
    let order = order(&project_type, repository.id.clone(), None).await?;

    let response = _app
        .get(format!("/api/order/checkOrderStatus?reference={}", order.reference))
        .header("Token", &project.value)
        .await;

    response.assert_status(400);
    let body: serde_json::Value = response.json();
    assert!(
        body["message"]
            .as_str()
            .unwrap_or_default()
            .contains("not supported"),
        "{}",
        body["message"]
    );

    Ok(())
}

#[laravel::test]
async fn an_unknown_order_is_rejected(_app: Application) -> laravel::Result<()> {
    let project_type = project_type();
    let project = project(&_app, &project_type, "xendit").await?;

    let response = _app
        .get("/api/order/checkOrderStatus?reference=UNKNOWN-ORDER")
        .header("Token", &project.value)
        .await;

    response.assert_status(400);
    let body: serde_json::Value = response.json();
    assert_eq!(body["message"], json!("Order Not Found"));

    Ok(())
}
