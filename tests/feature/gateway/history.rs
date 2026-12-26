//! Gateway history parity (`GatewayHistoryService::fetchHistory`).

use crate::common;

use app::enums::PaymentModeType;
use app::models::{PaymentGateway, PaymentRepository};
use app::models::response::history::HistoryFilters;
use app::services::payment::gateway_history_service::GatewayHistoryService;
use laravel::http::client;
use laravel::model::create;
use laravel::testing::prelude::*;
use serde_json::json;

async fn repository(gateway_key: &str, value: serde_json::Value) -> laravel::Result<PaymentRepository> {
    let gateway = create!(PaymentGateway {
        id: uuid::Uuid::new_v4().to_string(),
        key: gateway_key.to_owned(),
        name: String::from("Gateway"),
        description: String::from("Gateway"),
    })
    .await?;

    create!(PaymentRepository {
        id: uuid::Uuid::new_v4().to_string(),
        payment_gateway_id: gateway.id,
        key: Some(format!("{gateway_key}_repo")),
        mode: PaymentModeType::Sandbox,
        value,
    })
    .await
}

fn filters() -> HistoryFilters {
    HistoryFilters {
        limit: 10,
        page: 1,
        ..Default::default()
    }
}

#[laravel::test]
async fn stripe_history_is_normalized(_app: Application) -> laravel::Result<()> {
    use app::enums::ProjectSlug;

    let repository = repository("stripe", json!({"stripe_secretkey": "sk_test"})).await?;

    let _lock = common::http_lock().await;
    let _http = client::fake().with(
        "api.stripe.com/v1/payment_intents*",
        json!({
            "has_more": true,
            "data": [{
                "id": "pi_1",
                "amount": 250000,
                "currency": "idr",
                "status": "succeeded",
                "payment_method_types": ["card", "qris"],
                "receipt_email": "buyer@example.test",
                "created": 1_700_000_000,
                "metadata": {"reference": "SCR-1"},
            }],
        }),
    );

    let result = GatewayHistoryService::fetch(ProjectSlug::Stripe, &repository, &filters())
        .await
        .unwrap();

    assert_eq!(result.gateway, "Stripe");
    assert!(result.has_more);
    assert_eq!(result.total, 1);
    let item = &result.items[0];
    assert_eq!(item.id, "pi_1");
    assert_eq!(item.reference, "SCR-1");
    // IDR has no minor unit, so the amount is not divided.
    assert_eq!(item.amount, 250_000.0);
    assert_eq!(item.currency, "IDR");
    assert_eq!(item.status, "SUCCEEDED");
    assert_eq!(item.payment_method, "card, qris");
    assert_eq!(item.customer, "buyer@example.test");
    assert!(item.created_at.is_some());

    Ok(())
}

#[laravel::test]
async fn a_usd_stripe_amount_is_in_cents(_app: Application) -> laravel::Result<()> {
    use app::enums::ProjectSlug;

    let repository = repository("stripe", json!({"stripe_secretkey": "sk_test"})).await?;
    let _lock = common::http_lock().await;
    let _http = client::fake().with(
        "api.stripe.com/v1/payment_intents*",
        json!({"has_more": false, "data": [{"id": "pi_2", "amount": 1050, "currency": "usd"}]}),
    );

    let result = GatewayHistoryService::fetch(ProjectSlug::Stripe, &repository, &filters())
        .await
        .unwrap();

    assert_eq!(result.items[0].amount, 10.5);
    assert_eq!(result.items[0].currency, "USD");
    // Without metadata the id is the reference.
    assert_eq!(result.items[0].reference, "pi_2");

    Ok(())
}

#[laravel::test]
async fn a_missing_secret_key_is_rejected(_app: Application) -> laravel::Result<()> {
    use app::enums::ProjectSlug;

    let repository = repository("stripe", json!({})).await?;

    let error = GatewayHistoryService::fetch(ProjectSlug::Stripe, &repository, &filters())
        .await
        .unwrap_err();

    assert_eq!(error.message, "Missing stripe_secretkey in repository configuration");

    Ok(())
}

#[laravel::test]
async fn xendit_history_is_normalized(_app: Application) -> laravel::Result<()> {
    use app::enums::ProjectSlug;

    let repository = repository("xendit", json!({"xendit_secretkey": "xnd_test"})).await?;

    let _lock = common::http_lock().await;
    let _http = client::fake().with(
        "api.xendit.co/v2/invoices*",
        json!([{
            "id": "inv_1",
            "external_id": "INV-REF-1",
            "amount": 50000,
            "currency": "IDR",
            "status": "PAID",
            "payment_method": "BANK_TRANSFER",
            "payer_email": "payer@example.test",
            "created": "2026-12-01T10:00:00.000Z",
        }]),
    );

    let result = GatewayHistoryService::fetch(ProjectSlug::Xendit, &repository, &filters())
        .await
        .unwrap();

    assert_eq!(result.gateway, "Xendit");
    assert_eq!(result.total, 1);
    let item = &result.items[0];
    assert_eq!(item.reference, "INV-REF-1");
    assert_eq!(item.status, "PAID");
    assert_eq!(item.payment_method, "BANK_TRANSFER");
    assert_eq!(item.customer, "payer@example.test");

    Ok(())
}

#[laravel::test]
async fn midtrans_history_tolerates_a_failed_inquiry(_app: Application) -> laravel::Result<()> {
    use app::enums::ProjectSlug;

    let repository = repository("midtrans", json!({"midtrans_serverkey": "SB-Mid-server"})).await?;

    let _lock = common::http_lock().await;
    let _http = client::fake().with(
        "api.sandbox.midtrans.com/v2/history*",
        client::response().status(500).body("boom"),
    );

    let result = GatewayHistoryService::fetch(ProjectSlug::Midtrans, &repository, &filters())
        .await
        .unwrap();

    // The PHP service logs the failure and returns an empty page.
    assert_eq!(result.gateway, "Midtrans");
    assert_eq!(result.total, 0);
    assert!(result.items.is_empty());

    Ok(())
}

#[laravel::test]
async fn duitku_reports_a_connected_inquiry(_app: Application) -> laravel::Result<()> {
    use app::enums::ProjectSlug;

    let repository = repository("duitku", json!({"duitku_merchantcode": "D1"})).await?;

    let result = GatewayHistoryService::fetch(ProjectSlug::Duitku, &repository, &filters())
        .await
        .unwrap();

    assert_eq!(result.gateway, "Duitku");
    assert_eq!(result.items.len(), 0);
    assert_eq!(
        result.message.as_deref(),
        Some("Duitku live transaction inquiry is connected.")
    );

    Ok(())
}
