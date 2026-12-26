//! Callback parity with `tests/Feature/WebhookSignatureEnforcementTest.php`.
//!
//! The PHP webhooks used to skip verification when credentials or the
//! signature were missing, which let anyone mark an order as paid. These
//! tests lock in the fail-closed behaviour: a rejected callback never changes
//! the order.

use app::enums::{OrderStatus, PaymentModeType, ProjectSlug};
use app::models::{Order, PaymentGateway, PaymentRepository, Project};
use laravel::model::create;
use laravel::testing::prelude::*;
use serde_json::json;

async fn gateway(key: &str) -> laravel::Result<PaymentGateway> {
    create!(PaymentGateway {
        id: uuid::Uuid::new_v4().to_string(),
        key: key.to_owned(),
        name: key.to_owned(),
        description: key.to_owned(),
    })
    .await
}

async fn repository(gateway: &PaymentGateway, value: serde_json::Value) -> laravel::Result<PaymentRepository> {
    create!(PaymentRepository {
        id: uuid::Uuid::new_v4().to_string(),
        payment_gateway_id: gateway.id.clone(),
        key: Some(format!("repo-{}", app::support::FormatHelper::random_string(8))),
        mode: PaymentModeType::Sandbox,
        value,
    })
    .await
}

async fn pending_order(reference: &str, repository_id: Option<String>) -> laravel::Result<Order> {
    let id = format!("WH-{}", app::support::FormatHelper::random_string(10).to_uppercase());

    create!(Order {
        id: id,
        payment_repository_id: repository_id,
        r#type: reference.split('-').next().unwrap_or_default().to_owned(),
        reference: reference.to_owned(),
        name: None,
        payment_method: Some(String::from("VA")),
        amount: laravel::numeric::Decimal::from(10000_i64),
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

async fn still_pending(order: &Order) -> bool {
    Order::find(order.id.clone())
        .await
        .ok()
        .flatten()
        .is_some_and(|fresh| fresh.status == Some(OrderStatus::Pending))
}

#[laravel::test]
async fn spnpay_callback_without_signature_is_rejected(_app: Application) -> laravel::Result<()> {
    let gateway = gateway("spnpay").await?;
    let repository = repository(
        &gateway,
        json!({"spnpay_secretkey": "sk", "spnpay_token": "tk"}),
    )
    .await?;
    let reference = format!("SPN-INV-NOSIG-{}", app::support::FormatHelper::random_string(6));
    let order = pending_order(&reference, Some(repository.id.clone())).await?;

    let response = _app
        .post("/api/callback/spnpay")
        .json(json!({"responseData": {"merchantRef": reference, "status": "success"}}))
        .await;

    response.assert_status(400);
    let body: serde_json::Value = response.json();
    assert_eq!(body["status"], json!(false));
    assert!(still_pending(&order).await, "the order is untouched");

    Ok(())
}

#[laravel::test]
async fn spnpay_callback_with_wrong_signature_is_rejected(_app: Application) -> laravel::Result<()> {
    let gateway = gateway("spnpay").await?;
    let repository = repository(
        &gateway,
        json!({"spnpay_secretkey": "sk", "spnpay_token": "tk"}),
    )
    .await?;
    let reference = format!("SPN-INV-BADSIG-{}", app::support::FormatHelper::random_string(6));
    let order = pending_order(&reference, Some(repository.id.clone())).await?;

    let response = _app
        .post("/api/callback/spnpay")
        .header("On-Signature", "not-a-real-signature")
        .json(json!({"responseData": {"merchantRef": reference, "status": "success"}}))
        .await;

    response.assert_status(400);
    assert!(still_pending(&order).await);

    Ok(())
}

#[laravel::test]
async fn spnpay_callback_without_configured_credentials_is_rejected(_app: Application) -> laravel::Result<()> {
    let gateway = gateway("spnpay").await?;
    let repository = repository(&gateway, json!({"some_other_key": "x"})).await?;
    let reference = format!("SPN-INV-NOCRED-{}", app::support::FormatHelper::random_string(6));
    let order = pending_order(&reference, Some(repository.id.clone())).await?;

    let response = _app
        .post("/api/callback/spnpay")
        .header("On-Signature", "anything")
        .json(json!({"responseData": {"merchantRef": reference, "status": "success"}}))
        .await;

    response.assert_status(400);
    let body: serde_json::Value = response.json();
    assert_eq!(body["data"], json!("SPNPay callback verification is not configured"));
    assert!(still_pending(&order).await);

    Ok(())
}

#[laravel::test]
async fn duitku_callback_without_signature_is_rejected(_app: Application) -> laravel::Result<()> {
    let gateway = gateway("duitku").await?;
    let repository = repository(
        &gateway,
        json!({"duitku_mk": "merchant", "duitku_mc": "secret"}),
    )
    .await?;
    let reference = format!("DK-ORDER-{}", app::support::FormatHelper::random_string(6));
    let order = pending_order(&reference, Some(repository.id.clone())).await?;

    let response = _app
        .post("/api/callback/duitku")
        .json(json!({
            "merchantOrderId": reference,
            "resultCode": "00",
            "paymentCode": "VA",
            "amount": "10000",
        }))
        .await;

    response.assert_status(400);
    assert!(still_pending(&order).await);

    Ok(())
}

#[laravel::test]
async fn duitku_callback_with_wrong_signature_is_rejected(_app: Application) -> laravel::Result<()> {
    let gateway = gateway("duitku").await?;
    let repository = repository(
        &gateway,
        json!({"duitku_mk": "merchant", "duitku_mc": "secret"}),
    )
    .await?;
    let reference = format!("DK-ORDER-{}", app::support::FormatHelper::random_string(6));
    let order = pending_order(&reference, Some(repository.id.clone())).await?;

    let response = _app
        .post("/api/callback/duitku")
        .json(json!({
            "merchantOrderId": reference,
            "resultCode": "00",
            "paymentCode": "VA",
            "amount": "10000",
            "signature": "deadbeef",
        }))
        .await;

    response.assert_status(400);
    assert!(still_pending(&order).await);

    Ok(())
}

#[laravel::test]
async fn duitku_callback_with_valid_signature_updates_the_order(_app: Application) -> laravel::Result<()> {
    let gateway = gateway("duitku").await?;
    let repository = repository(
        &gateway,
        json!({"duitku_mk": "merchant", "duitku_mc": "secret"}),
    )
    .await?;

    // A project for the reference prefix, and the payment method the callback names.
    let project_type = format!("DK{}", app::support::FormatHelper::random_string(4).to_uppercase());
    create!(Project {
        name: String::from("Duitku Test"),
        r#type: project_type.clone(),
        key: String::from("key"),
        slug: String::from("duitku"),
        secure: String::from("secure"),
        value: format!("project-token-{}", app::support::FormatHelper::random_string(8)),
        callback: String::from("https://merchant.invalid/callback"),
    })
    .await?;

    let method = create!(app::models::PaymentMethod {
        key: format!("VA-{}", app::support::FormatHelper::random_string(6)),
        category_id: None,
        payment_gateway_id: Some(gateway.id.clone()),
        image: None,
        name: String::from("Virtual Account"),
        bank_code: None,
        is_active: true,
    })
    .await?;

    let reference = format!("{project_type}-ORDER-{}", app::support::FormatHelper::random_string(6));
    let order = pending_order(&reference, Some(repository.id.clone())).await?;

    let signature = app::support::signature::duitku_callback("secret", "10000", &reference, "merchant");

    let response = _app
        .post("/api/callback/duitku")
        .json(json!({
            "merchantOrderId": reference,
            "resultCode": "00",
            "paymentCode": method.key,
            "amount": "10000",
            "signature": signature,
        }))
        .await;

    response.assert_ok();

    let fresh = Order::find(order.id.clone()).await?.expect("order still exists");
    assert_eq!(fresh.status, Some(OrderStatus::Success));
    assert_eq!(fresh.payment_method.as_deref(), Some(method.key.as_str()));
    assert!(fresh.callback.is_some(), "the raw callback body is stored");

    Ok(())
}

#[test]
fn project_slug_of_the_reference_resolves_the_gateway() {
    assert_eq!(ProjectSlug::from_name("duitku"), ProjectSlug::Duitku);
    assert_eq!(ProjectSlug::from_name("AGI"), ProjectSlug::BankAgi);
}

/// The test callback is a development aid: production answers 404.
#[laravel::test]
async fn the_test_callback_echoes_outside_production(_app: Application) {
    use app::http::handlers::callback::callback_test_enabled;
    use laravel::config::app::Environment;

    assert!(!callback_test_enabled(&Environment::Production));
    assert!(callback_test_enabled(&Environment::Local));
    assert!(callback_test_enabled(&Environment::Testing));

    // The test environment is not production, so the endpoint answers.
    let response = _app
        .post("/api/callback/test")
        .json(serde_json::json!({"hello": "world"}))
        .await;
    response.assert_ok();

    let body: serde_json::Value = response.json();
    assert_eq!(body["message"], serde_json::json!("Success Callback Test"));
    assert_eq!(body["data"]["received"], serde_json::json!(true));
    assert_eq!(body["data"]["method"], serde_json::json!("POST"));
    assert_eq!(body["data"]["data"], serde_json::json!({"hello": "world"}));
}

/// A Duitku callback queues the merchant callback, as `SendMerchantCallback`
/// in PHP: the job retries a failed delivery.
#[laravel::test]
async fn a_duitku_callback_dispatches_the_merchant_callback(_app: Application) -> laravel::Result<()> {
    use laravel::queue;

    let gateway = gateway("duitku").await?;
    let repository = repository(&gateway, json!({"duitku_mk": "merchant", "duitku_mc": "secret"})).await?;

    let project_type = format!("DK{}", app::support::FormatHelper::random_string(4).to_uppercase());
    create!(Project {
        name: String::from("Duitku Test"),
        r#type: project_type.clone(),
        key: String::from("key"),
        slug: String::from("duitku"),
        secure: String::from("secure"),
        value: format!("project-token-{}", app::support::FormatHelper::random_string(8)),
        callback: String::from("https://merchant.invalid/callback"),
    })
    .await?;

    let method = create!(app::models::PaymentMethod {
        key: format!("VA-{}", app::support::FormatHelper::random_string(6)),
        category_id: None,
        payment_gateway_id: Some(gateway.id.clone()),
        image: None,
        name: String::from("Virtual Account"),
        bank_code: None,
        is_active: true,
    })
    .await?;

    let reference = format!("{project_type}-ORDER-{}", app::support::FormatHelper::random_string(6));
    let _order = pending_order(&reference, Some(repository.id.clone())).await?;
    let signature = app::support::signature::duitku_callback("secret", "10000", &reference, "merchant");

    let handle = queue::fake();

    _app.post("/api/callback/duitku")
        .json(json!({
            "merchantOrderId": reference,
            "resultCode": "00",
            "paymentCode": method.key,
            "amount": "10000",
            "signature": signature,
        }))
        .await
        .assert_ok();

    handle.assert_pushed::<app::jobs::SendMerchantCallback>();

    Ok(())
}
