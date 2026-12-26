//! Status normalization parity (`OrderStatusResource`).

use app::enums::{OrderStatus, PaymentModeType, ProjectSlug};
use app::models::Order;
use app::support::order_status_resource::{normalize, STRIPE_ZERO_DECIMAL_CURRENCIES};
use serde_json::json;

/// An in-memory order, as the resource reads it (no database needed).
fn order(status: Option<OrderStatus>, amount: i64) -> Order {
    Order {
        id: String::from("20260101-00001"),
        payment_repository_id: None,
        r#type: String::from("PT"),
        reference: String::from("PT-M-1"),
        name: None,
        payment_method: Some(String::from("VA")),
        amount: laravel::numeric::Decimal::from(amount),
        expired_at: None,
        value: None,
        address: None,
        phone: None,
        status,
        mode: PaymentModeType::Sandbox,
        email: None,
        request: None,
        response: None,
        callback: None,
        url: None,
        return_url: None,
        notes: None,
        created_at: None,
        updated_at: None,
        gateway_reference: Some(String::from("gw-ref")),
        gateway_bill_number: None,
        __connection: laravel::model::__Connection::default(),
    }
}

#[test]
fn duitku_maps_status_codes() {
    let order = order(Some(OrderStatus::Pending), 1000);

    let success = normalize(&order, ProjectSlug::Duitku, &json!({"statusCode": "00", "amount": "1000"}));
    assert_eq!(success.status, OrderStatus::Success);
    assert_eq!(success.gateway_status.as_deref(), Some("00"));
    assert_eq!(success.amount, 1000.0);

    let pending = normalize(&order, ProjectSlug::Duitku, &json!({"statusCode": "01"}));
    assert_eq!(pending.status, OrderStatus::Pending);

    let expired = normalize(&order, ProjectSlug::Duitku, &json!({"statusCode": "02", "statusMessage": "Transaction Expired"}));
    assert_eq!(expired.status, OrderStatus::Expired);
    let failed = normalize(&order, ProjectSlug::Duitku, &json!({"statusCode": "02", "statusMessage": "Failed"}));
    assert_eq!(failed.status, OrderStatus::Failed);

    // An unknown code keeps the stored status.
    let unknown = normalize(&order, ProjectSlug::Duitku, &json!({"statusCode": "99"}));
    assert_eq!(unknown.status, OrderStatus::Pending);
}

#[test]
fn midtrans_maps_transaction_status() {
    let order = order(Some(OrderStatus::Pending), 500);

    let settlement = normalize(&order, ProjectSlug::Midtrans, &json!({"transaction_status": "settlement", "gross_amount": "500.00"}));
    assert_eq!(settlement.status, OrderStatus::Success);
    assert_eq!(settlement.amount, 500.0);

    let challenge = normalize(
        &order,
        ProjectSlug::Midtrans,
        &json!({"transaction_status": "capture", "payment_type": "credit_card", "fraud_status": "challenge"}),
    );
    assert_eq!(challenge.status, OrderStatus::Failed);

    let capture = normalize(
        &order,
        ProjectSlug::Midtrans,
        &json!({"transaction_status": "capture", "payment_type": "credit_card", "fraud_status": "accept"}),
    );
    assert_eq!(capture.status, OrderStatus::Success);

    assert_eq!(
        normalize(&order, ProjectSlug::Midtrans, &json!({"transaction_status": "pending"})).status,
        OrderStatus::Pending
    );
    assert_eq!(
        normalize(&order, ProjectSlug::Midtrans, &json!({"transaction_status": "expire"})).status,
        OrderStatus::Expired
    );
    assert_eq!(
        normalize(&order, ProjectSlug::Midtrans, &json!({"transaction_status": "deny"})).status,
        OrderStatus::Failed
    );
}

#[test]
fn xendit_maps_status_names() {
    let order = order(Some(OrderStatus::Pending), 750);

    let paid = normalize(&order, ProjectSlug::Xendit, &json!({"status": "PAID", "amount": 750, "id": "inv_1"}));
    assert_eq!(paid.status, OrderStatus::Success);
    assert_eq!(paid.gateway_reference.as_deref(), Some("inv_1"));

    let expired = normalize(&order, ProjectSlug::Xendit, &json!({"status": "EXPIRED"}));
    assert_eq!(expired.status, OrderStatus::Expired);

    // An unknown status keeps the stored one.
    let unknown = normalize(&order, ProjectSlug::Xendit, &json!({"status": "SOMETHING"}));
    assert_eq!(unknown.status, OrderStatus::Pending);
}

#[test]
fn stripe_checkout_session_and_payment_intent() {
    let order = order(Some(OrderStatus::Pending), 10_000);

    let paid = normalize(
        &order,
        ProjectSlug::Stripe,
        &json!({"object": "checkout.session", "payment_status": "paid", "amount_total": 12345, "currency": "myr"}),
    );
    assert_eq!(paid.status, OrderStatus::Success);
    // Cents are converted back to the currency unit.
    assert_eq!(paid.amount, 123.45);
    assert_eq!(paid.currency, "MYR");

    let expired = normalize(
        &order,
        ProjectSlug::Stripe,
        &json!({"object": "checkout.session", "status": "expired", "amount_total": 100}),
    );
    assert_eq!(expired.status, OrderStatus::Expired);

    let intent_ok = normalize(&order, ProjectSlug::Stripe, &json!({"status": "succeeded", "amount": 5000}));
    assert_eq!(intent_ok.status, OrderStatus::Success);
    assert_eq!(intent_ok.amount, 50.0);

    let intent_processing = normalize(&order, ProjectSlug::Stripe, &json!({"status": "processing"}));
    assert_eq!(intent_processing.status, OrderStatus::Pending);

    let canceled = normalize(&order, ProjectSlug::Stripe, &json!({"status": "canceled"}));
    assert_eq!(canceled.status, OrderStatus::Failed);
}

#[test]
fn stripe_zero_decimal_currencies_are_not_divided() {
    let order = order(Some(OrderStatus::Pending), 1000);

    let jpy = normalize(
        &order,
        ProjectSlug::Stripe,
        &json!({"object": "payment_intent", "status": "succeeded", "amount": 1500, "currency": "jpy"}),
    );

    assert!(STRIPE_ZERO_DECIMAL_CURRENCIES.contains(&"jpy"));
    assert_eq!(jpy.amount, 1500.0);
}

#[test]
fn bank_agi_maps_latest_transaction_status() {
    let order = order(Some(OrderStatus::Pending), 900);

    let success = normalize(
        &order,
        ProjectSlug::BankAgi,
        &json!({"latestTransactionStatus": "00", "amount": {"value": "900.00", "currency": "IDR"}, "originalReferenceNo": "ref-1"}),
    );
    assert_eq!(success.status, OrderStatus::Success);
    assert_eq!(success.amount, 900.0);
    assert_eq!(success.gateway_reference.as_deref(), Some("ref-1"));

    let failed = normalize(&order, ProjectSlug::BankAgi, &json!({"latestTransactionStatus": "06"}));
    assert_eq!(failed.status, OrderStatus::Failed);

    let pending = normalize(&order, ProjectSlug::BankAgi, &json!({"latestTransactionStatus": "01"}));
    assert_eq!(pending.status, OrderStatus::Pending);
}

#[test]
fn unknown_gateway_falls_back_to_the_stored_order() {
    let order = order(Some(OrderStatus::Failed), 42);

    let normalized = normalize(&order, ProjectSlug::Spnpay, &json!({}));

    assert_eq!(normalized.status, OrderStatus::Failed);
    assert_eq!(normalized.amount, 42.0);
    assert_eq!(normalized.currency, "IDR");
    assert_eq!(normalized.payment_method.as_deref(), Some("VA"));
}
