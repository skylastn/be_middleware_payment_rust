//! Bank AGI adapter rejection paths.
//!
//! The shared HTTP fake and cached bank token are process/Redis-wide, so this
//! file runs its cases serially (`--test-threads=1`) and each case uses its own
//! repository. The QRIS success path lives in `gateway_bank_agi.rs`.

use crate::common;

use app::enums::PaymentModeType;
use app::models::{PaymentGateway, PaymentRepository, Project};
use laravel::http::client;
use laravel::model::create;
use laravel::testing::prelude::*;
use serde_json::json;

const BASE_URL: &str = "https://bagiapisandbox.ag.co.id";

fn generate_keys() -> String {
    let rsa = openssl::rsa::Rsa::generate(2048).expect("generate RSA key");
    let private = openssl::pkey::PKey::from_rsa(rsa).expect("private key");

    String::from_utf8(private.private_key_to_pem_pkcs8().expect("private pem")).expect("utf8")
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
            "bank_client_id": "our-client-id",
            "bank_client_secret": "c2VjcmV0",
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

/// Fake the token handshake and the QRIS generation.
fn fake_agi(qr_response: serde_json::Value) -> client::HttpFake {
    client::fake()
        .with(
            "bagiapisandbox.ag.co.id/api/v1/bisnap/access-token",
            json!({"responseCode": "2007300", "accessToken": "agi-token", "expiresIn": "900"}),
        )
        .with("bagiapisandbox.ag.co.id/snap/api/v1.0/qr/qr-mpm-generate", qr_response)
}

#[laravel::test]
async fn a_response_without_qr_content_is_rejected(_app: Application) -> laravel::Result<()> {
    let private_pem = generate_keys();
    let repository = repository(&private_pem).await?;
    let project = project(&_app).await?;

    let _lock = common::http_lock().await;
    let _http = fake_agi(json!({"responseCode": "2001700", "additionalInfo": {"billNumber": "B"}}));

    let request = app::models::request::payment::OrderRequest {
        payment_repository_id: Some(repository.id.clone()),
        merchant_order_id: format!("M-{}", app::support::FormatHelper::random_string(8)),
        amount: 1000.0,
        payment_method: Some(String::from("qris")),
        ..Default::default()
    };
    let error = app::services::payment::gateway::bank_agi::create_order(&project, &request)
        .await
        .unwrap_err();

    assert_eq!(error.message, "AGI QRIS response is missing qrContent or billNumber");

    Ok(())
}

#[laravel::test]
async fn only_qris_is_supported(_app: Application) -> laravel::Result<()> {
    let private_pem = generate_keys();
    let repository = repository(&private_pem).await?;
    let project = project(&_app).await?;

    let request = app::models::request::payment::OrderRequest {
        payment_repository_id: Some(repository.id.clone()),
        merchant_order_id: String::from("M-1"),
        amount: 100.0,
        payment_method: Some(String::from("BCAVA")),
        ..Default::default()
    };
    let error = app::services::payment::gateway::bank_agi::create_order(&project, &request)
        .await
        .unwrap_err();

    assert_eq!(error.message, "AGI only supports QRIS with the supplied documentation");

    Ok(())
}

#[laravel::test]
async fn a_bank_error_response_is_rejected(_app: Application) -> laravel::Result<()> {
    let private_pem = generate_keys();
    let repository = repository(&private_pem).await?;
    let project = project(&_app).await?;

    let _lock = common::http_lock().await;
    let _http = fake_agi(json!({"responseCode": "4001701", "responseMessage": "Invalid Amount"}));

    let request = app::models::request::payment::OrderRequest {
        payment_repository_id: Some(repository.id.clone()),
        merchant_order_id: format!("M-{}", app::support::FormatHelper::random_string(8)),
        amount: 1000.0,
        payment_method: Some(String::from("qris")),
        ..Default::default()
    };
    let error = app::services::payment::gateway::bank_agi::create_order(&project, &request)
        .await
        .unwrap_err();

    assert_eq!(error.message, "Invalid Amount");

    Ok(())
}

#[test]
fn amounts_are_formatted_like_the_php_service() {
    use app::services::payment::gateway::bank_agi::format_amount;

    assert_eq!(format_amount(&json!("00100.5")), "100.50");
    assert_eq!(format_amount(&json!("+1000")), "1000.00");
    assert_eq!(format_amount(&json!(0)), "0.00");
    assert_eq!(format_amount(&json!("000")), "0.00");
    assert_eq!(format_amount(&json!("1234.567")), "1234.567");
}

/// Rejections use Laravel's validator wording, as the PHP service reports them.
#[laravel::test]
async fn input_validation_matches_the_php_messages(_app: Application) -> laravel::Result<()> {
    let private_pem = generate_keys();
    let repository = repository(&private_pem).await?;
    let project = project(&_app).await?;

    let base = || app::models::request::payment::OrderRequest {
        payment_repository_id: Some(repository.id.clone()),
        merchant_order_id: String::from("M-1"),
        amount: 1000.0,
        payment_method: Some(String::from("qris")),
        ..Default::default()
    };

    // merchantOrderId too long
    let mut request = base();
    request.merchant_order_id = "X".repeat(101);
    assert_eq!(
        app::services::payment::gateway::bank_agi::create_order(&project, &request).await.unwrap_err().message,
        "The merchant order id field must not be greater than 100 characters."
    );

    // amount above the maximum
    let mut request = base();
    request.amount = 10_000_000_000_000.0;
    assert_eq!(
        app::services::payment::gateway::bank_agi::create_order(&project, &request).await.unwrap_err().message,
        "The payment amount field must not be greater than 9999999999999.99."
    );

    // amount below the minimum
    let mut request = base();
    request.amount = 0.0;
    assert_eq!(
        app::services::payment::gateway::bank_agi::create_order(&project, &request).await.unwrap_err().message,
        "The payment amount field must be at least 0.01."
    );

    // expiryPeriod out of range
    let mut request = base();
    request.expiry_period = Some(1441);
    assert_eq!(
        app::services::payment::gateway::bank_agi::create_order(&project, &request).await.unwrap_err().message,
        "The expiry period field must be between 1 and 1440."
    );

    Ok(())
}
