//! Bank AGI adapter parity: QRIS generation, validation, and the hosted link.
//!
//! One Bank AGI scenario runs per process: the HTTP fake and the cached bank
//! token are process/Redis-wide, so separate cases live in separate files
//! (`gateway_bank_agi_cases.rs` holds the rejection paths).

use crate::common;

use app::enums::{OrderStatus, PaymentModeType};
use app::models::{Order, PaymentGateway, PaymentRepository, Project};
use laravel::http::client;
use laravel::model::create;
use laravel::testing::prelude::*;
use serde_json::json;

const BASE_URL: &str = "https://bagiapisandbox.ag.co.id";

fn generate_keys() -> (String, String) {
    let rsa = openssl::rsa::Rsa::generate(2048).expect("generate RSA key");
    let private = openssl::pkey::PKey::from_rsa(rsa).expect("private key");

    (
        String::from_utf8(private.private_key_to_pem_pkcs8().expect("private pem")).expect("utf8"),
        String::from_utf8(private.public_key_to_pem().expect("public pem")).expect("utf8"),
    )
}

async fn repository(private_pem: &str) -> laravel::Result<PaymentRepository> {
    let gateway = create!(PaymentGateway {
        id: uuid::Uuid::new_v4().to_string(),
        key: String::from("bank_agi"),
        name: String::from("Bank AGI"),
        description: String::from("Bank AGI"),
    })
    .await?;

    create!(PaymentRepository {
        id: uuid::Uuid::new_v4().to_string(),
        payment_gateway_id: gateway.id.clone(),
        key: Some(format!("agi_{}", app::support::FormatHelper::random_string(8))),
        mode: PaymentModeType::Sandbox,
        value: json!({
            "base_url": BASE_URL,
            "channel_id": "95221",
            // Unique per run: the B2B token is cached per client id and secret.
            "bank_client_id": format!("client-{}", app::support::FormatHelper::random_string(10)),
            // The bank secret is Base64 (it keys the HMAC signature).
            "bank_client_secret": base64::Engine::encode(
                &base64::engine::general_purpose::STANDARD,
                app::support::FormatHelper::random_string(16),
            ),
            "private_key": private_pem,
            "merchant_id": "ID1026000004068",
            "merchant_user": "MERCHANT-USER",
        }),
    })
    .await
}

async fn project(_app: &Application) -> laravel::Result<Project> {
    create!(Project {
        name: String::from("AGI Adapter"),
        r#type: format!("AG{}", app::support::FormatHelper::random_string(6).to_uppercase()),
        key: String::from("key"),
        slug: String::from("bank_agi"),
        secure: String::from("secure"),
        value: format!("token-{}", app::support::FormatHelper::random_string(20)),
        callback: String::from("https://merchant.invalid/callback"),
    })
    .await
}


#[laravel::test]
async fn qris_order_stores_the_qr_and_bill_number(_app: Application) -> laravel::Result<()> {
    common::reset_order_counter().await?;
    let (private_pem, _public) = generate_keys();
    let repository = repository(&private_pem).await?;
    let project = project(&_app).await?;

    let _lock = common::http_lock().await;
    let _http = client::fake()
        .with(
            "bagiapisandbox.ag.co.id/api/v1/bisnap/access-token",
            json!({"responseCode": "2007300", "accessToken": "agi-token", "expiresIn": "900"}),
        )
        .with(
            "bagiapisandbox.ag.co.id/snap/api/v1.0/qr/qr-mpm-generate",
            json!({
                "responseCode": "2001700",
                "responseMessage": "Successful",
                "referenceNo": "AGI-REF-1",
                "qrContent": "00020101021226670016COM.GOJEK.WWW01189360",
                "additionalInfo": {"billNumber": "BILL-123", "expiryTime": "31-12-2026 23:59:59"},
            }),
        );

    let request = app::models::request::payment::OrderRequest {
        payment_repository_id: Some(repository.id.clone()),
        merchant_order_id: format!("M-{}", app::support::FormatHelper::random_string(8)),
        amount: 15_000.0,
        payment_method: Some(String::from("qris")),
        ..Default::default()
    };
    let (order, result) = app::services::payment::gateway::bank_agi::create_order(&project, &request)
        .await
        .unwrap();

    assert_eq!(result.message, "Success Create Order AGI QRIS");
    assert_eq!(result.link.as_deref(), Some("00020101021226670016COM.GOJEK.WWW01189360"));

    // `orders.id` has no primary key and the shared test database keeps rows
    // from earlier runs, so the row is found by its unique reference.
    let stored = Order::query()
        .filter(Order::reference.eq(order.reference.clone()))
        .first()
        .await?
        .expect("order stored");
    assert_eq!(stored.status, Some(OrderStatus::Pending));
    assert_eq!(stored.gateway_bill_number.as_deref(), Some("BILL-123"));
    assert_eq!(stored.gateway_reference.as_deref(), Some("AGI-REF-1"));
    assert_eq!(stored.payment_method.as_deref(), Some("AGI_QRIS"));
    assert_eq!(stored.value.as_deref(), Some("00020101021226670016COM.GOJEK.WWW01189360"));
    assert!(stored.expired_at.is_some());

    Ok(())
}
