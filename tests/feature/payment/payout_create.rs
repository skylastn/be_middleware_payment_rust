//! Payout creation (`POST /api/payout/create`) and `POST /api/order/set-success`.

use crate::common;

use app::enums::{OrderStatus, PaymentModeType, PayoutGateway, TransferStatus};
use app::models::{Order, PaymentGateway, PaymentRepository, Payout, PayoutHistory, Project};
use laravel::http::client;
use laravel::model::create;
use laravel::testing::prelude::*;
use serde_json::json;

async fn project(_app: &Application, project_type: &str, slug: &str) -> laravel::Result<Project> {
    create!(Project {
        name: String::from("Payout Test"),
        r#type: project_type.to_owned(),
        key: String::from("key"),
        slug: slug.to_owned(),
        secure: String::from("secure"),
        value: format!("token-{}", app::support::FormatHelper::random_string(20)),
        callback: String::from("https://merchant.invalid/callback"),
    })
    .await
}

async fn stripe_repository() -> laravel::Result<PaymentRepository> {
    let gateway = create!(PaymentGateway {
        id: uuid::Uuid::new_v4().to_string(),
        key: String::from("stripe"),
        name: String::from("Stripe"),
        description: String::from("Stripe"),
    })
    .await?;

    create!(PaymentRepository {
        id: uuid::Uuid::new_v4().to_string(),
        payment_gateway_id: gateway.id.clone(),
        key: Some(format!("stripe_{}", app::support::FormatHelper::random_string(8))),
        mode: PaymentModeType::Sandbox,
        value: json!({"stripe_secretkey": "sk_test"}),
    })
    .await
}

fn project_type() -> String {
    format!("PY{}", app::support::FormatHelper::random_string(6).to_uppercase())
}

#[laravel::test]
async fn a_payout_is_created_and_submitted_to_stripe(_app: Application) -> laravel::Result<()> {
    let project_type = project_type();
    let project = project(&_app, &project_type, "stripe").await?;
    let _repository = stripe_repository().await?;

    let _lock = common::http_lock().await;
    let _http = client::fake().with(
        "api.stripe.com/*",
        json!({"id": "po_123", "status": "pending", "amount": 1000}),
    );

    // `payouts.internal_id` is unique, and rows from earlier runs survive.
    let caller_reference = format!("CALLER-{}", app::support::FormatHelper::random_string(10));

    let response = _app
        .post("/api/payout/create")
        .header("Token", &project.value)
        .json(json!({
            "amount": 10.5,
            "currency": "myr",
            "gateway": "stripe",
            "mode": "sandbox",
            "bank_details": {"bank_account": "1234567890"},
            "reference": caller_reference,
        }))
        .await;

    response.assert_ok();
    let body: serde_json::Value = response.json();
    assert_eq!(body["message"], json!("Payout created successfully"));
    assert_eq!(body["data"]["transfer_id"], json!("po_123"));
    assert_eq!(body["data"]["status"], json!("processing"));
    assert!(body["data"]["reference"].as_str().unwrap_or_default().starts_with(&project_type));

    let payout = Payout::query()
        .filter(Payout::internal_id.eq(caller_reference.clone()))
        .first()
        .await?
        .expect("the payout was stored");
    assert_eq!(payout.status, TransferStatus::Processing.as_str());
    assert_eq!(payout.gateway, PayoutGateway::Stripe);

    let history = PayoutHistory::query()
        .filter(PayoutHistory::payout_id.eq(payout.id.clone()))
        .get()
        .await?;
    assert_eq!(history.len(), 2, "created then gateway_processing");

    Ok(())
}

#[laravel::test]
async fn a_payout_without_a_stripe_secret_is_rejected(_app: Application) -> laravel::Result<()> {
    let project_type = project_type();
    let project = project(&_app, &project_type, "stripe").await?;

    let response = _app
        .post("/api/payout/create")
        .header("Token", &project.value)
        .json(json!({
            "amount": 10.0,
            "gateway": "stripe",
            "bank_details": {"bank_account": "123"},
        }))
        .await;

    response.assert_status(400);
    let body: serde_json::Value = response.json();
    assert_eq!(body["status"], json!(false));

    Ok(())
}

#[laravel::test]
async fn a_payout_with_an_unsupported_gateway_is_rejected(_app: Application) -> laravel::Result<()> {
    let project_type = project_type();
    let project = project(&_app, &project_type, "stripe").await?;

    let response = _app
        .post("/api/payout/create")
        .header("Token", &project.value)
        .json(json!({
            "amount": 10.0,
            "gateway": "duitku",
            "bank_details": {"bank_account": "123"},
        }))
        .await;

    response.assert_status(400);
    let body: serde_json::Value = response.json();
    assert!(
        body["message"]
            .as_str()
            .unwrap_or_default()
            .contains("not implemented yet"),
        "{}",
        body["message"]
    );

    Ok(())
}

#[laravel::test]
async fn a_payout_validates_its_payload(_app: Application) -> laravel::Result<()> {
    let project_type = project_type();
    let project = project(&_app, &project_type, "stripe").await?;

    // Missing amount.
    _app.post("/api/payout/create")
        .header("Token", &project.value)
        .json(json!({"bank_details": {"bank_account": "1"}}))
        .await
        .assert_status(400);

    // Missing bank account.
    _app.post("/api/payout/create")
        .header("Token", &project.value)
        .json(json!({"amount": 5, "bank_details": {}}))
        .await
        .assert_status(400);

    // A private callback URL is an SSRF risk and is refused.
    _app.post("/api/payout/create")
        .header("Token", &project.value)
        .json(json!({
            "amount": 5,
            "bank_details": {"bank_account": "1"},
            "callback_url": "http://127.0.0.1/callback",
        }))
        .await
        .assert_status(400);

    Ok(())
}

#[laravel::test]
async fn set_success_marks_a_pending_order_success(_app: Application) -> laravel::Result<()> {
    let project_type = project_type();
    let project = project(&_app, &project_type, "stripe").await?;

    let order = create!(Order {
        id: format!("{}-{}", chrono::Utc::now().format("%Y%m%d"), app::support::FormatHelper::random_string(5)),
        payment_repository_id: None,
        r#type: project_type.clone(),
        reference: format!("{project_type}-SET-1"),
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

    let response = _app
        .post("/api/order/set-success")
        .header("Token", &project.value)
        .json(json!({"reference": order.reference}))
        .await;

    response.assert_ok();
    let fresh = Order::find(order.id.clone()).await?.expect("order still exists");
    assert_eq!(fresh.status, Some(OrderStatus::Success));

    Ok(())
}

#[laravel::test]
async fn set_success_rejects_an_unknown_order(_app: Application) -> laravel::Result<()> {
    let project_type = project_type();
    let project = project(&_app, &project_type, "stripe").await?;

    let response = _app
        .post("/api/order/set-success")
        .header("Token", &project.value)
        .json(json!({"reference": "UNKNOWN-REFERENCE"}))
        .await;

    response.assert_status(400);
    let body: serde_json::Value = response.json();
    assert_eq!(body["message"], json!("Order Not Found"));

    Ok(())
}
