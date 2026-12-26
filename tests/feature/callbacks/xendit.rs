//! Xendit invoice callback parity.
//!
//! Xendit authenticates with a shared token in the `x-callback-token`
//! header, not with a body signature.

use app::enums::{OrderStatus, PaymentModeType};
use app::models::{Order, PaymentGateway, PaymentRepository, Project};
use laravel::model::create;
use laravel::testing::prelude::*;
use serde_json::json;

const CALLBACK_TOKEN: &str = "xnd_callback_token_test";

async fn fixture(_app: &Application) -> laravel::Result<PaymentRepository> {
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
        key: Some(format!("xendit_{}", app::support::FormatHelper::random_string(8))),
        mode: PaymentModeType::Sandbox,
        value: json!({"xendit_secretkey": "xnd_development", "xendit_tokencallback": CALLBACK_TOKEN}),
    })
    .await?;

    create!(Project {
        name: String::from("Xendit Test"),
        r#type: String::from("XND"),
        key: String::from("key"),
        slug: String::from("xendit"),
        secure: String::from("secure"),
        value: format!("token-{}", app::support::FormatHelper::random_string(8)),
        callback: String::from("https://merchant.invalid/callback"),
    })
    .await?;

    Ok(repository)
}

async fn pending_order(reference: &str, repository_id: String) -> laravel::Result<Order> {
    create!(Order {
        id: format!("{}-{}", chrono::Utc::now().format("%Y%m%d"), app::support::FormatHelper::random_string(5)),
        payment_repository_id: Some(repository_id),
        r#type: String::from("XND"),
        reference: reference.to_owned(),
        name: None,
        payment_method: None,
        amount: laravel::numeric::Decimal::from(30_000_i64),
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

#[laravel::test]
async fn paid_invoice_marks_the_order_success(_app: Application) -> laravel::Result<()> {
    let repository = fixture(&_app).await?;
    let reference = format!("XND-{}", app::support::FormatHelper::random_string(8));
    let order = pending_order(&reference, repository.id.clone()).await?;

    let response = _app
        .post("/api/callback/xendit")
        .header("x-callback-token", CALLBACK_TOKEN)
        .json(json!({
            "external_id": reference,
            "status": "PAID",
            "payment_channel": "BCA",
            "paid_amount": 30000,
        }))
        .await;

    response.assert_ok();

    let fresh = Order::find(order.id.clone()).await?.expect("order still exists");
    assert_eq!(fresh.status, Some(OrderStatus::Success));
    assert_eq!(fresh.payment_method.as_deref(), Some("BCA"));
    assert!(fresh.callback.is_some());

    Ok(())
}

#[laravel::test]
async fn expired_invoice_marks_the_order_expired(_app: Application) -> laravel::Result<()> {
    let repository = fixture(&_app).await?;
    let reference = format!("XND-{}", app::support::FormatHelper::random_string(8));
    let order = pending_order(&reference, repository.id.clone()).await?;

    _app.post("/api/callback/xendit")
        .header("x-callback-token", CALLBACK_TOKEN)
        .json(json!({"external_id": reference, "status": "EXPIRED"}))
        .await
        .assert_ok();

    let fresh = Order::find(order.id.clone()).await?.expect("order still exists");
    assert_eq!(fresh.status, Some(OrderStatus::Expired));

    Ok(())
}

#[laravel::test]
async fn a_wrong_callback_token_is_rejected(_app: Application) -> laravel::Result<()> {
    let repository = fixture(&_app).await?;
    let reference = format!("XND-{}", app::support::FormatHelper::random_string(8));
    let order = pending_order(&reference, repository.id.clone()).await?;

    let response = _app
        .post("/api/callback/xendit")
        .header("x-callback-token", "wrong-token")
        .json(json!({"external_id": reference, "status": "PAID"}))
        .await;

    response.assert_status(400);

    let fresh = Order::find(order.id.clone()).await?.expect("order still exists");
    assert_eq!(fresh.status, Some(OrderStatus::Pending), "the order is untouched");

    Ok(())
}

#[laravel::test]
async fn a_missing_callback_token_is_rejected(_app: Application) -> laravel::Result<()> {
    let repository = fixture(&_app).await?;
    let reference = format!("XND-{}", app::support::FormatHelper::random_string(8));
    let order = pending_order(&reference, repository.id.clone()).await?;

    let response = _app
        .post("/api/callback/xendit")
        .json(json!({"external_id": reference, "status": "PAID"}))
        .await;

    response.assert_status(400);

    let fresh = Order::find(order.id.clone()).await?.expect("order still exists");
    assert_eq!(fresh.status, Some(OrderStatus::Pending));

    Ok(())
}

#[laravel::test]
async fn an_unknown_order_is_rejected(_app: Application) -> laravel::Result<()> {
    let _repository = fixture(&_app).await?;

    let response = _app
        .post("/api/callback/xendit")
        .header("x-callback-token", CALLBACK_TOKEN)
        .json(json!({"external_id": "XND-DOES-NOT-EXIST", "status": "PAID"}))
        .await;

    response.assert_status(400);

    Ok(())
}

/// The socket notification is dispatched after a callback, as PHP does with
/// `SendNotificationJob::dispatch($order->getReference())`.
#[laravel::test]
async fn a_paid_invoice_notifies_the_socket_service(_app: Application) -> laravel::Result<()> {
    use laravel::queue;

    let repository = fixture(&_app).await?;
    let reference = format!("XND-{}", app::support::FormatHelper::random_string(8));
    let _order = pending_order(&reference, repository.id.clone()).await?;

    let handle = queue::fake();

    _app.post("/api/callback/xendit")
        .header("x-callback-token", CALLBACK_TOKEN)
        .json(json!({
            "external_id": reference,
            "status": "PAID",
            "payment_channel": "BCA",
            "paid_amount": 30000,
        }))
        .await
        .assert_ok();

    handle.assert_pushed::<app::jobs::SendNotificationJob>();

    Ok(())
}

#[laravel::test]
async fn a_late_expired_callback_does_not_overwrite_a_paid_order(_app: Application) -> laravel::Result<()> {
    let repository = fixture(&_app).await?;
    let reference = format!("XND-{}", app::support::FormatHelper::random_string(8));
    let mut order = pending_order(&reference, repository.id.clone()).await?;
    laravel::model::update!(order {
        status: OrderStatus::Success,
    })
    .await?;

    _app.post("/api/callback/xendit")
        .header("x-callback-token", CALLBACK_TOKEN)
        .json(json!({"external_id": reference, "status": "EXPIRED"}))
        .await
        .assert_ok();

    let fresh = Order::find(order.id.clone()).await?.expect("order still exists");
    assert_eq!(fresh.status, Some(OrderStatus::Success));

    Ok(())
}
