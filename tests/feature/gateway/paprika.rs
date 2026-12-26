//! Paprika adapter parity: the B2B token, QRIS, and VA flows.

use crate::common;

use app::enums::{OrderStatus, PaymentModeType};
use app::models::{Order, PaymentGateway, PaymentMethod, PaymentRepository, Project};
use laravel::http::client;
use laravel::model::create;
use laravel::testing::prelude::*;
use serde_json::json;

const CLIENT_KEY: &str = "paprika-client-key";
const CLIENT_SECRET: &str = "paprika-client-secret";

struct Keys {
    private_pem: String,
    public_pem: String,
}

fn generate_keys() -> Keys {
    let rsa = openssl::rsa::Rsa::generate(2048).expect("generate RSA key");
    let private = openssl::pkey::PKey::from_rsa(rsa).expect("private key");

    Keys {
        private_pem: String::from_utf8(private.private_key_to_pem_pkcs8().expect("private pem")).expect("utf8"),
        public_pem: String::from_utf8(private.public_key_to_pem().expect("public pem")).expect("utf8"),
    }
}

async fn repository(keys: &Keys) -> laravel::Result<PaymentRepository> {
    let gateway = create!(PaymentGateway {
        id: uuid::Uuid::new_v4().to_string(),
        key: String::from("paprika"),
        name: String::from("Paprika"),
        description: String::from("Paprika"),
    })
    .await?;

    create!(PaymentRepository {
        id: uuid::Uuid::new_v4().to_string(),
        payment_gateway_id: gateway.id.clone(),
        key: Some(format!("paprika_{}", app::support::FormatHelper::random_string(8))),
        mode: PaymentModeType::Sandbox,
        value: json!({
            "base_url": "https://sandbox.paprika.invalid",
            "api_key_paprika": CLIENT_KEY,
            "api_client": CLIENT_KEY,
            "api_secret_paprika": CLIENT_SECRET,
            "api_secret": CLIENT_SECRET,
            "private_key": keys.private_pem,
            "public_key_paprika": keys.public_pem,
        }),
    })
    .await
}

async fn project(_app: &Application, project_type: &str) -> laravel::Result<Project> {
    create!(Project {
        name: String::from("Paprika Adapter"),
        r#type: project_type.to_owned(),
        key: String::from("key"),
        slug: String::from("paprika"),
        secure: String::from("secure"),
        value: format!("token-{}", app::support::FormatHelper::random_string(20)),
        callback: String::from("https://merchant.invalid/callback"),
    })
    .await
}

fn project_type() -> String {
    format!("PA{}", app::support::FormatHelper::random_string(6).to_uppercase())
}

/// A fake token endpoint plus the business endpoint.
fn fake_paprika(token_response: serde_json::Value, business_response: serde_json::Value) -> client::HttpFake {
    client::fake()
        .with("sandbox.paprika.invalid/api/snap/v1.0/access-token/b2b", token_response)
        .with("sandbox.paprika.invalid/api/snap/v1.0/*", business_response)
}

#[laravel::test]
async fn qris_order_stores_the_qr_content(_app: Application) -> laravel::Result<()> {
    let keys = generate_keys();
    let _repository = repository(&keys).await?;
    let project_type = project_type();
    let project = project(&_app, &project_type).await?;

    let _lock = common::http_lock().await;
    let _http = fake_paprika(
        json!({"responseCode": "2007300", "accessToken": "snap-token"}),
        json!({"responseCode": "2004700", "qrContent": "00020101021226", "qrUrl": "https://qr.invalid/1"}),
    );

    let request = app::models::request::payment::OrderRequest {
        merchant_order_id: format!("M-{}", app::support::FormatHelper::random_string(8)),
        amount: 5000.0,
        payment_method: Some(String::from("qris")),
        ..Default::default()
    };
    let (order, result) = app::services::payment::gateway::paprika::create_order(&project, &request).await.unwrap();

    assert_eq!(result.message, "Success Create Order Paprika");
    assert_eq!(result.link.as_deref(), Some("00020101021226"));

    let stored = Order::find(order.id.clone()).await?.expect("order stored");
    assert_eq!(stored.status, Some(OrderStatus::Pending));
    assert_eq!(stored.value.as_deref(), Some("00020101021226"));
    assert_eq!(stored.url.as_deref(), Some("https://qr.invalid/1"), "the QR url wins for the URL");
    assert!(stored.request.is_some(), "the signed body is stored");

    Ok(())
}

#[laravel::test]
async fn va_order_stores_the_virtual_account_number(_app: Application) -> laravel::Result<()> {
    let keys = generate_keys();
    let _repository = repository(&keys).await?;
    let project_type = project_type();
    let project = project(&_app, &project_type).await?;

    // A Paprika VA method: its key is the payment method, its bankCode the bank.
    let gateway = create!(PaymentGateway {
        id: uuid::Uuid::new_v4().to_string(),
        key: String::from("paprika"),
        name: String::from("Paprika"),
        description: String::from("Paprika"),
    })
    .await?;
    let method_key = format!("VA-{}", app::support::FormatHelper::random_string(6).to_uppercase());
    create!(PaymentMethod {
        key: method_key.clone(),
        category_id: None,
        payment_gateway_id: Some(gateway.id.clone()),
        image: None,
        name: String::from("Paprika VA"),
        bank_code: Some(String::from("0611")),
        is_active: true,
    })
    .await?;

    let _lock = common::http_lock().await;
    let _http = fake_paprika(
        json!({"responseCode": "2007300", "accessToken": "snap-token"}),
        json!({"responseCode": "2001800", "virtualAccountData": {"virtualAccountNo": "8277081122334455"}}),
    );

    let request = app::models::request::payment::OrderRequest {
        merchant_order_id: format!("M-{}", app::support::FormatHelper::random_string(8)),
        amount: 7500.0,
        payment_method: Some(method_key.clone()),
        ..Default::default()
    };
    let (order, result) = app::services::payment::gateway::paprika::create_order(&project, &request).await.unwrap();

    assert_eq!(result.link.as_deref(), Some("8277081122334455"));
    let stored = Order::find(order.id.clone()).await?.expect("order stored");
    assert_eq!(stored.value.as_deref(), Some("8277081122334455"));
    assert_eq!(stored.payment_method.as_deref(), Some(method_key.as_str()));

    Ok(())
}

#[laravel::test]
async fn a_rejected_paprika_response_fails_the_order(_app: Application) -> laravel::Result<()> {
    let keys = generate_keys();
    let _repository = repository(&keys).await?;
    let project_type = project_type();
    let project = project(&_app, &project_type).await?;

    let _lock = common::http_lock().await;
    let _http = fake_paprika(
        json!({"responseCode": "2007300", "accessToken": "snap-token"}),
        json!({"responseCode": "4004701", "responseMessage": "Invalid amount"}),
    );

    let request = app::models::request::payment::OrderRequest {
        merchant_order_id: format!("M-{}", app::support::FormatHelper::random_string(8)),
        amount: 100.0,
        payment_method: Some(String::from("qris")),
        ..Default::default()
    };
    let error = app::services::payment::gateway::paprika::create_order(&project, &request)
        .await
        .unwrap_err();

    assert_eq!(error.message, "Invalid amount");

    Ok(())
}

#[laravel::test]
async fn an_unsupported_payment_method_is_rejected(_app: Application) -> laravel::Result<()> {
    let keys = generate_keys();
    let _repository = repository(&keys).await?;
    let project_type = project_type();
    let project = project(&_app, &project_type).await?;

    let request = app::models::request::payment::OrderRequest {
        merchant_order_id: String::from("M-1"),
        amount: 100.0,
        payment_method: Some(String::from("UNKNOWN-METHOD")),
        ..Default::default()
    };
    let error = app::services::payment::gateway::paprika::create_order(&project, &request)
        .await
        .unwrap_err();

    assert!(error.message.contains("no supported payment method"), "{}", error.message);

    Ok(())
}

#[laravel::test]
async fn a_missing_payment_method_is_rejected(_app: Application) -> laravel::Result<()> {
    let keys = generate_keys();
    let _repository = repository(&keys).await?;
    let project_type = project_type();
    let project = project(&_app, &project_type).await?;

    let request = app::models::request::payment::OrderRequest {
        merchant_order_id: String::from("M-1"),
        amount: 100.0,
        ..Default::default()
    };
    let error = app::services::payment::gateway::paprika::create_order(&project, &request)
        .await
        .unwrap_err();

    assert_eq!(error.message, "payment method is requred");

    Ok(())
}

#[laravel::test]
async fn version_two_returns_the_hosted_checkout_link(_app: Application) -> laravel::Result<()> {
    let keys = generate_keys();
    let _repository = repository(&keys).await?;
    let project_type = project_type();
    let project = project(&_app, &project_type).await?;

    let _lock = common::http_lock().await;
    let _http = fake_paprika(
        json!({"responseCode": "2007300", "accessToken": "snap-token"}),
        json!({"responseCode": "2004700", "qrContent": "00020101021226"}),
    );

    let request = app::models::request::payment::OrderRequest {
        merchant_order_id: format!("M-{}", app::support::FormatHelper::random_string(8)),
        amount: 5000.0,
        payment_method: Some(String::from("qris")),
        version: Some(String::from("2")),
        ..Default::default()
    };
    let (order, result) = app::services::payment::gateway::paprika::create_order(&project, &request).await.unwrap();

    let link = result.link.expect("a checkout link");
    assert!(link.contains("/detailpayment?token="), "{link}");
    assert!(link.contains(&order.reference));

    // The token is stored in Redis for the client page.
    let token = link.split("token=").nth(1).and_then(|rest| rest.split('&').next()).unwrap();
    assert!(app::services::RedisService::get_payment_token(token).await?.is_some());

    Ok(())
}
