//! Bank AGI SNAP parity.
//!
//! Covers the B2B access-token handshake (RSA over `clientKey|timestamp`) and
//! the QRIS callback (HMAC-SHA512 over `METHOD:path:token:sha256(body):timestamp`).

use app::enums::{OrderStatus, PaymentModeType};
use app::http::handlers::bank_agi::{map_callback_status, should_ignore_status_transition};
use app::models::{Order, PaymentGateway, PaymentRepository};
use laravel::model::create;
use laravel::testing::prelude::*;
use serde_json::json;

struct Keys {
    private_pem: String,
    public_pem: String,
}

fn generate_keys() -> Keys {
    let rsa = openssl::rsa::Rsa::generate(2048).expect("generate RSA key");
    let private = openssl::pkey::PKey::from_rsa(rsa).expect("private key");
    let public_pem = private.public_key_to_pem().expect("public pem");

    Keys {
        private_pem: String::from_utf8(private.private_key_to_pem_pkcs8().expect("private pem")).expect("utf8"),
        public_pem: String::from_utf8(public_pem).expect("utf8"),
    }
}

const CLIENT_SECRET: &str = "YWdpLXRlc3Qtc2VjcmV0";

/// A client key unique to one test, so stale rows never match.
fn client_key() -> String {
    format!("agi-client-{}", app::support::FormatHelper::random_string(10))
}

async fn repository(keys: &Keys, client_key: &str) -> laravel::Result<PaymentRepository> {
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
            "client_key": client_key,
            "client_secret": CLIENT_SECRET,
            "bank_public_key": keys.public_pem,
            "bank_client_id": "our-outbound-id",
            "merchant_id": "ID1234567890123",
        }),
    })
    .await
}

fn now_timestamp() -> String {
    let now: jiff::Timestamp = laravel::now().into();
    now.strftime("%Y-%m-%dT%H:%M:%S%:z").to_string()
}

fn rsa_sign(message: &str, private_pem: &str) -> String {
    use base64::Engine as _;

    let key = openssl::pkey::PKey::private_key_from_pem(private_pem.as_bytes()).expect("key");
    let mut signer = openssl::sign::Signer::new(openssl::hash::MessageDigest::sha256(), &key).expect("signer");
    signer.update(message.as_bytes()).expect("update");
    let signature = signer.sign_to_vec().expect("sign");

    base64::engine::general_purpose::STANDARD.encode(signature)
}

fn symmetric_signature(token: &str, body: &str, timestamp: &str, path: &str) -> String {
    app::support::signature::bank_agi_symmetric(CLIENT_SECRET, "POST", path, token, body, timestamp)
        .expect("signature")
}

async fn issue_token(_app: &Application, keys: &Keys, client_key: &str) -> String {
    let timestamp = now_timestamp();
    let signature = rsa_sign(&format!("{client_key}|{timestamp}"), &keys.private_pem);

    let response = _app
        .post("/api/bank/agi/access-token")
        .header("X-CLIENT-KEY", client_key)
        .header("X-TIMESTAMP", timestamp)
        .header("X-SIGNATURE", signature)
        .json(json!({"grantType": "client_credentials"}))
        .await;

    response.assert_ok();
    let body: serde_json::Value = response.json();
    assert_eq!(body["responseCode"], json!("2007300"));
    assert_eq!(body["tokenType"], json!("Bearer"));

    body["accessToken"].as_str().expect("access token").to_owned()
}

async fn order_for(repository_id: String, reference: &str, bill_number: &str) -> laravel::Result<Order> {
    create!(Order {
        id: format!("{}-{}", chrono::Utc::now().format("%Y%m%d"), app::support::FormatHelper::random_string(5)),
        payment_repository_id: Some(repository_id),
        r#type: String::from("AGI"),
        reference: reference.to_owned(),
        name: None,
        payment_method: Some(String::from("QRIS")),
        amount: laravel::numeric::Decimal::from(10_000_i64),
        expired_at: None,
        value: None,
        address: None,
        phone: None,
        status: Some(OrderStatus::Pending),
        mode: PaymentModeType::Sandbox,
        email: None,
        request: Some(
            json!({
                "merchantId": "ID1234567890123",
                "additionalInfo": {"merchantUser": "AGI-USER"},
                "amount": {"value": "10000.00"},
            })
            .to_string(),
        ),
        response: None,
        callback: None,
        url: None,
        return_url: None,
        notes: None,
        gateway_reference: None,
        gateway_bill_number: Some(bill_number.to_owned()),
    })
    .await
}

fn qris_body(bill_number: &str, status: &str) -> serde_json::Value {
    json!({
        "originalReferenceNo": format!("ref-{bill_number}"),
        "latestTransactionStatus": status,
        "additionalInfo": {
            "merchantId": "ID1234567890123",
            "merchantUser": "AGI-USER",
            "billNumber": bill_number,
        },
        "amount": {"value": "10000.00", "currency": "IDR"},
    })
}

#[laravel::test]
async fn access_token_is_issued_for_a_valid_rsa_handshake(app: Application) -> laravel::Result<()> {
    let keys = generate_keys();
    let client_key = client_key();
    let _repository = repository(&keys, &client_key).await?;

    let token = issue_token(&app, &keys, &client_key).await;
    assert!(!token.is_empty());

    // A second handshake with a wrong signature is refused.
    let timestamp = now_timestamp();
    let bad = app
        .post("/api/bank/agi/access-token")
        .header("X-CLIENT-KEY", client_key)
        .header("X-TIMESTAMP", timestamp.clone())
        .header("X-SIGNATURE", "bm90LWEtc2lnbmF0dXJl")
        .json(json!({"grantType": "client_credentials"}))
        .await;
    bad.assert_unauthorized();
    let body: serde_json::Value = bad.json();
    assert_eq!(body["responseCode"], json!("4017300"));

    // An unknown client key is refused too.
    let unknown = app
        .post("/api/bank/agi/access-token")
        .header("X-CLIENT-KEY", "unknown-client")
        .header("X-TIMESTAMP", timestamp)
        .header("X-SIGNATURE", "bm90LWEtc2lnbmF0dXJl")
        .json(json!({"grantType": "client_credentials"}))
        .await;
    unknown.assert_unauthorized();

    Ok(())
}

#[laravel::test]
async fn qris_callback_updates_the_order(app: Application) -> laravel::Result<()> {
    let keys = generate_keys();
    let client_key = client_key();
    let repository = repository(&keys, &client_key).await?;
    let token = issue_token(&app, &keys, &client_key).await;

    let bill_number = format!("BILL-{}", app::support::FormatHelper::random_string(8));
    let reference = format!("AGI-{}", app::support::FormatHelper::random_string(8));
    let order = order_for(repository.id.clone(), &reference, &bill_number).await?;

    let body = qris_body(&bill_number, "00");
    let body_text = serde_json::to_string(&body).unwrap();
    let timestamp = now_timestamp();
    let signature = symmetric_signature(&token, &body_text, &timestamp, "/api/bank/agi/notify-qris");

    let response = app
        .post("/api/bank/agi/notify-qris")
        .header("X-PARTNER-ID", "partner")
        .header("X-TIMESTAMP", timestamp)
        .header("X-SIGNATURE", signature)
        .header("X-EXTERNAL-ID", "external-1")
        .header("CHANNEL-ID", "channel-1")
        .header("Content-Type", "application/json")
        .header("Authorization", format!("Bearer {token}"))
        .body(body_text)
        .await;

    response.assert_ok();
    let payload: serde_json::Value = response.json();
    assert_eq!(payload["responseCode"], json!("2001900"));

    let fresh = Order::find(order.id.clone()).await?.expect("order still exists");
    assert_eq!(fresh.status, Some(OrderStatus::Success));
    assert!(fresh.callback.is_some());

    Ok(())
}

#[laravel::test]
async fn qris_callback_with_a_bad_signature_is_rejected(app: Application) -> laravel::Result<()> {
    let keys = generate_keys();
    let client_key = client_key();
    let repository = repository(&keys, &client_key).await?;
    let token = issue_token(&app, &keys, &client_key).await;

    let bill_number = format!("BILL-{}", app::support::FormatHelper::random_string(8));
    let order = order_for(repository.id.clone(), &format!("AGI-BADSIG-{}", app::support::FormatHelper::random_string(6)), &bill_number).await?;

    let body = qris_body(&bill_number, "00");
    let body_text = serde_json::to_string(&body).unwrap();
    let timestamp = now_timestamp();

    let response = app
        .post("/api/bank/agi/notify-qris")
        .header("X-PARTNER-ID", "partner")
        .header("X-TIMESTAMP", timestamp)
        .header("X-SIGNATURE", "deadbeef")
        .header("X-EXTERNAL-ID", "external-1")
        .header("CHANNEL-ID", "channel-1")
        .header("Content-Type", "application/json")
        .header("Authorization", format!("Bearer {token}"))
        .body(body_text)
        .await;

    response.assert_unauthorized();

    let fresh = Order::find(order.id.clone()).await?.expect("order still exists");
    assert_eq!(fresh.status, Some(OrderStatus::Pending), "the order is untouched");

    Ok(())
}

#[laravel::test]
async fn qris_callback_without_a_token_is_rejected(app: Application) -> laravel::Result<()> {
    let keys = generate_keys();
    let client_key = client_key();
    let repository = repository(&keys, &client_key).await?;

    let bill_number = format!("BILL-{}", app::support::FormatHelper::random_string(8));
    let order = order_for(repository.id.clone(), &format!("AGI-NOTOKEN-{}", app::support::FormatHelper::random_string(6)), &bill_number).await?;

    let body = qris_body(&bill_number, "00");
    let body_text = serde_json::to_string(&body).unwrap();
    let timestamp = now_timestamp();

    let response = app
        .post("/api/bank/agi/notify-qris")
        .header("X-PARTNER-ID", "partner")
        .header("X-TIMESTAMP", timestamp)
        .header("X-SIGNATURE", "deadbeef")
        .header("X-EXTERNAL-ID", "external-1")
        .header("CHANNEL-ID", "channel-1")
        .header("Content-Type", "application/json")
        .body(body_text)
        .await;

    response.assert_unauthorized();
    let payload: serde_json::Value = response.json();
    assert_eq!(payload["responseCode"], json!("4011903"));

    let fresh = Order::find(order.id.clone()).await?.expect("order still exists");
    assert_eq!(fresh.status, Some(OrderStatus::Pending));

    Ok(())
}

#[laravel::test]
async fn qris_callback_for_an_unknown_bill_number_is_404(app: Application) -> laravel::Result<()> {
    let keys = generate_keys();
    let client_key = client_key();
    let _repository = repository(&keys, &client_key).await?;
    let token = issue_token(&app, &keys, &client_key).await;

    let body = qris_body("BILL-UNKNOWN", "00");
    let body_text = serde_json::to_string(&body).unwrap();
    let timestamp = now_timestamp();
    let signature = symmetric_signature(&token, &body_text, &timestamp, "/api/bank/agi/notify-qris");

    let response = app
        .post("/api/bank/agi/notify-qris")
        .header("X-PARTNER-ID", "partner")
        .header("X-TIMESTAMP", timestamp)
        .header("X-SIGNATURE", signature)
        .header("X-EXTERNAL-ID", "external-1")
        .header("CHANNEL-ID", "channel-1")
        .header("Content-Type", "application/json")
        .header("Authorization", format!("Bearer {token}"))
        .body(body_text)
        .await;

    response.assert_not_found();
    let payload: serde_json::Value = response.json();
    assert_eq!(payload["responseCode"], json!("4041901"));

    Ok(())
}

#[laravel::test]
async fn notify_va_answers_501(_app: Application) {
    let response = _app.post("/api/bank/agi/notify-va").json(json!({})).await;

    response.assert_status(501);
    let payload: serde_json::Value = response.json();
    assert_eq!(payload["responseCode"], json!("5012500"));
}

#[test]
fn status_mapping_matches_the_php_service() {
    assert_eq!(map_callback_status("00"), Some(OrderStatus::Success));
    assert_eq!(map_callback_status("05"), Some(OrderStatus::Failed));
    assert_eq!(map_callback_status("06"), Some(OrderStatus::Failed));
    for pending in ["01", "02", "03"] {
        assert_eq!(map_callback_status(pending), Some(OrderStatus::Pending));
    }
    assert_eq!(map_callback_status("99"), None);
}

#[test]
fn ignored_transitions_match_the_php_service() {
    // A succeeded order never changes.
    assert!(should_ignore_status_transition(Some(OrderStatus::Success), Some(OrderStatus::Failed)));
    // An unknown next status is ignored.
    assert!(should_ignore_status_transition(Some(OrderStatus::Pending), None));
    // The same status is a no-op.
    assert!(should_ignore_status_transition(Some(OrderStatus::Pending), Some(OrderStatus::Pending)));
    // Pending after a failure is ignored: a failed order does not go back.
    assert!(should_ignore_status_transition(Some(OrderStatus::Failed), Some(OrderStatus::Pending)));
    // A pending order can become success.
    assert!(!should_ignore_status_transition(Some(OrderStatus::Pending), Some(OrderStatus::Success)));
}
