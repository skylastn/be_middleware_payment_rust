//! `POST /api/order/stripe/confirm` parity.

use crate::common;

use app::enums::{OrderStatus, PaymentModeType};
use app::models::{Order, PaymentGateway, PaymentRepository, Project};
use laravel::http::client;
use laravel::model::create;
use laravel::testing::prelude::*;
use serde_json::json;

async fn setup(_app: &Application, response: serde_json::Value) -> laravel::Result<(Project, client::HttpFake, String)> {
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
        key: Some(format!("stripe_{}", app::support::FormatHelper::random_string(8))),
        mode: PaymentModeType::Sandbox,
        value: json!({"stripe_secretkey": "sk_test"}),
    })
    .await?;

    let project_type = format!("SC{}", app::support::FormatHelper::random_string(6).to_uppercase());
    let project = create!(Project {
        name: String::from("Confirm Test"),
        r#type: project_type.clone(),
        key: String::from("key"),
        slug: String::from("stripe"),
        secure: String::from("secure"),
        value: format!("token-{}", app::support::FormatHelper::random_string(20)),
        callback: String::from("https://merchant.invalid/callback"),
    })
    .await?;

    let reference = format!("{project_type}-CONF-{}", app::support::FormatHelper::random_string(6));
    let _order = create!(Order {
        id: format!("{}-{}", chrono::Utc::now().format("%Y%m%d"), app::support::FormatHelper::random_string(5)),
        payment_repository_id: Some(repository.id.clone()),
        r#type: project_type.clone(),
        reference: reference.clone(),
        name: None,
        payment_method: Some(String::from("card")),
        amount: laravel::numeric::Decimal::from(5000_i64),
        expired_at: None,
        value: None,
        address: None,
        phone: None,
        status: Some(OrderStatus::Pending),
        mode: PaymentModeType::Sandbox,
        email: None,
        request: None,
        response: Some(json!({"object": "payment_intent", "id": "pi_123"}).to_string()),
        callback: None,
        url: None,
        return_url: None,
        notes: None,
        gateway_reference: None,
        gateway_bill_number: None,
    })
    .await?;

    let _lock = common::http_lock().await;
    let fake = client::fake().with("api.stripe.com/v1/payment_intents/pi_123/confirm", response);

    Ok((project, fake, reference))
}

#[laravel::test]
async fn a_succeeded_intent_marks_the_order_success(_app: Application) -> laravel::Result<()> {
    let (project, _http, reference) = setup(&_app, json!({"id": "pi_123", "status": "succeeded"})).await?;

    let response = _app
        .post("/api/order/stripe/confirm")
        .header("Token", &project.value)
        .json(json!({"reference": reference, "payment_method": "pm_card_visa"}))
        .await;

    response.assert_ok();
    let body: serde_json::Value = response.json();
    assert_eq!(body["data"]["message"], json!("Stripe card confirmation processed"));
    assert_eq!(body["data"]["status"], json!("succeeded"));

    let stored = Order::query()
        .filter(Order::reference.eq(reference.as_str()))
        .first()
        .await?
        .expect("order exists");
    assert_eq!(stored.status, Some(OrderStatus::Success));

    Ok(())
}

#[laravel::test]
async fn a_requires_action_intent_keeps_the_order_pending(_app: Application) -> laravel::Result<()> {
    let (project, _http, reference) = setup(&_app, json!({"id": "pi_123", "status": "requires_action"})).await?;

    _app.post("/api/order/stripe/confirm")
        .header("Token", &project.value)
        .json(json!({"reference": reference, "payment_method": "pm_card_visa"}))
        .await
        .assert_ok();

    let stored = Order::query()
        .filter(Order::reference.eq(reference.as_str()))
        .first()
        .await?
        .expect("order exists");
    assert_eq!(stored.status, Some(OrderStatus::Pending));

    Ok(())
}

#[laravel::test]
async fn a_canceled_intent_expires_the_order(_app: Application) -> laravel::Result<()> {
    let (project, _http, reference) = setup(&_app, json!({"id": "pi_123", "status": "canceled"})).await?;

    _app.post("/api/order/stripe/confirm")
        .header("Token", &project.value)
        .json(json!({"reference": reference, "payment_method": "pm_card_visa"}))
        .await
        .assert_ok();

    let stored = Order::query()
        .filter(Order::reference.eq(reference.as_str()))
        .first()
        .await?
        .expect("order exists");
    assert_eq!(stored.status, Some(OrderStatus::Expired));

    Ok(())
}

#[laravel::test]
async fn an_order_without_a_payment_intent_is_rejected(_app: Application) -> laravel::Result<()> {
    let (project, _http, _reference) = setup(&_app, json!({"id": "pi_123", "status": "succeeded"})).await?;

    // A checkout-session order cannot be confirmed as a card payment.
    let reference = format!("{}-HOSTED-{}", project.r#type, app::support::FormatHelper::random_string(6));
    create!(Order {
        id: format!("{}-{}", chrono::Utc::now().format("%Y%m%d"), app::support::FormatHelper::random_string(5)),
        payment_repository_id: None,
        r#type: project.r#type.clone(),
        reference: reference.clone(),
        name: None,
        payment_method: None,
        amount: laravel::numeric::Decimal::from(1000_i64),
        expired_at: None,
        value: None,
        address: None,
        phone: None,
        status: Some(OrderStatus::Pending),
        mode: PaymentModeType::Sandbox,
        email: None,
        request: None,
        response: Some(json!({"object": "checkout.session", "id": "cs_1"}).to_string()),
        callback: None,
        url: None,
        return_url: None,
        notes: None,
        gateway_reference: None,
        gateway_bill_number: None,
    })
    .await?;

    let response = _app
        .post("/api/order/stripe/confirm")
        .header("Token", &project.value)
        .json(json!({"reference": reference, "payment_method": "pm_card_visa"}))
        .await;

    response.assert_status(400);
    let body: serde_json::Value = response.json();
    assert!(
        body["message"].as_str().unwrap_or_default().contains("direct card confirmation"),
        "{}",
        body["message"]
    );

    Ok(())
}

#[laravel::test]
async fn a_missing_card_input_is_rejected(_app: Application) -> laravel::Result<()> {
    let (project, _http, reference) = setup(&_app, json!({"id": "pi_123", "status": "succeeded"})).await?;

    let response = _app
        .post("/api/order/stripe/confirm")
        .header("Token", &project.value)
        .json(json!({"reference": reference}))
        .await;

    response.assert_status(400);
    let body: serde_json::Value = response.json();
    assert!(
        body["message"].as_str().unwrap_or_default().contains("Provide payment_method"),
        "{}",
        body["message"]
    );

    Ok(())
}

#[laravel::test]
async fn a_non_stripe_project_is_rejected(_app: Application) -> laravel::Result<()> {
    let project = create!(Project {
        name: String::from("Other"),
        r#type: String::from("OTH"),
        key: String::from("key"),
        slug: String::from("xendit"),
        secure: String::from("secure"),
        value: format!("token-{}", app::support::FormatHelper::random_string(20)),
        callback: String::from("https://merchant.invalid/callback"),
    })
    .await?;

    let response = _app
        .post("/api/order/stripe/confirm")
        .header("Token", &project.value)
        .json(json!({"reference": "OTH-1", "payment_method": "pm_card_visa"}))
        .await;

    response.assert_status(400);
    let body: serde_json::Value = response.json();
    assert_eq!(body["message"], json!("Stripe confirm only supported for Stripe projects"));

    Ok(())
}
