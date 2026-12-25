//! Paprika callback parity with `tests/Feature/PaprikaCallbackTest.php`.
//!
//! The callback authenticates with a SNAP bearer token and an `X-SIGNATURE`
//! header: HMAC-SHA512 over `METHOD:path:token:sha256(body):timestamp`, keyed
//! by the client secret.

use app::enums::{OrderStatus, PaymentModeType};
use app::models::{Order, PaymentGateway, PaymentRepository, Project};
use laravel::model::create;
use laravel::testing::prelude::*;
use serde_json::json;

const CLIENT_KEY: &str = "a1b2c3d4-e5f6-7890-abcd-ef1234567890";
const CLIENT_SECRET: &str = "test-client-secret-cb";
const BEARER: &str = "test-bearer-token";

struct Fixture {
    repository: PaymentRepository,
}

async fn fixture(_app: &Application) -> laravel::Result<Fixture> {
    let gateway = create!(PaymentGateway {
        id: uuid::Uuid::new_v4().to_string(),
        key: String::from("paprika"),
        name: String::from("Paprika"),
        description: String::from("Paprika Payment Gateway"),
    })
    .await?;

    let repository = create!(PaymentRepository {
        id: uuid::Uuid::new_v4().to_string(),
        payment_gateway_id: gateway.id.clone(),
        key: Some(format!("paprika_sandbox_{}", app::support::FormatHelper::random_string(8))),
        mode: PaymentModeType::Sandbox,
        value: json!({
            "api_key_paprika": "test-api-key-paprika",
            "api_secret_paprika": "test-api-secret-paprika",
            "api_client": CLIENT_KEY,
            "api_secret": CLIENT_SECRET,
        }),
    })
    .await?;

    create!(Project {
        name: String::from("Paprika Test Project"),
        r#type: String::from("AD"),
        key: String::from("testkey1234"),
        slug: String::from("paprika"),
        secure: String::from("testsecure1234567890"),
        value: app::support::FormatHelper::random_string(60),
        callback: String::from("https://example.invalid/callback"),
    })
    .await?;

    // The SNAP bearer token must exist in Redis for the callback to accept it.
    app::services::RedisService::store_snap_access_token(BEARER, CLIENT_KEY, 900).await?;

    Ok(Fixture { repository })
}

async fn pending_order(reference: &str, repository_id: String) -> laravel::Result<Order> {
    create!(Order {
        id: format!("{}-{}", chrono::Utc::now().format("%Y%m%d"), app::support::FormatHelper::random_string(5)),
        payment_repository_id: Some(repository_id),
        r#type: String::from("AD"),
        reference: reference.to_owned(),
        name: None,
        payment_method: None,
        amount: laravel::numeric::Decimal::from(100_000_i64),
        expired_at: None,
        value: None,
        address: None,
        phone: None,
        status: Some(OrderStatus::Pending),
        mode: PaymentModeType::Sandbox,
        email: None,
        request: Some(format!("{{\"partnerReferenceNo\":\"{reference}\"}}")),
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

/// Sign a callback body the way Paprika does.
fn signed_headers(body: &serde_json::Value, path: &str) -> Vec<(&'static str, String)> {
    use sha2::Digest as _;

    let now: jiff::Timestamp = laravel::now().into();
    let timestamp = now.strftime("%Y-%m-%dT%H:%M:%S%:z").to_string();
    let request_body = serde_json::to_string(body).unwrap_or_default();
    let body_hash = hex::encode(sha2::Sha256::digest(request_body.as_bytes()));
    let string_to_sign = format!("POST:{path}:{BEARER}:{body_hash}:{timestamp}");

    let signature = {
        use hmac::Mac as _;
        let mut mac = hmac::Hmac::<sha2::Sha512>::new_from_slice(CLIENT_SECRET.as_bytes()).unwrap();
        mac.update(string_to_sign.as_bytes());
        base64_encode(&mac.finalize().into_bytes())
    };

    vec![
        ("Authorization", format!("Bearer {BEARER}")),
        ("X-SIGNATURE", signature),
        ("X-TIMESTAMP", timestamp.to_owned()),
        ("X-PARTNER-ID", CLIENT_KEY.to_owned()),
    ]
}

fn base64_encode(value: &[u8]) -> String {
    use base64::Engine as _;

    base64::engine::general_purpose::STANDARD.encode(value)
}

fn send(
    app: &Application,
    body: serde_json::Value,
    headers: Vec<(&'static str, String)>,
) -> laravel::testing::TestRequest {
    let mut request = app.post("/api/paprika/callback").json(body);
    for (name, value) in headers {
        request = request.header(name, value);
    }

    request
}

#[laravel::test]
async fn paprika_callback_success_updates_order_status(app: Application) -> laravel::Result<()> {
    let fixture = fixture(&app).await?;
    let reference = format!("AD-FM-{}", app::support::FormatHelper::random_string(8));
    let order = pending_order(&reference, fixture.repository.id.clone()).await?;

    let body = json!({
        "originalPartnerReferenceNo": reference,
        "originalReferenceNo": reference,
        "latestTransactionStatus": "00",
        "amount": {"value": "100000.00", "currency": "IDR"},
    });
    let headers = signed_headers(&body, "/api/paprika/callback");

    let response = send(&app, body, headers).await;

    response.assert_ok();
    let payload: serde_json::Value = response.json();
    assert_eq!(payload["responseCode"], json!("2002600"));
    assert_eq!(payload["responseMessage"], json!("Success"));

    let fresh = Order::find(order.id.clone()).await?.expect("order still exists");
    assert_eq!(fresh.status, Some(OrderStatus::Success));
    assert!(fresh.callback.is_some());
    assert!(
        fresh.callback.as_deref().unwrap_or_default().contains(&reference),
        "the callback body is stored"
    );

    Ok(())
}

#[laravel::test]
async fn paprika_callback_failed_updates_order_status(app: Application) -> laravel::Result<()> {
    let fixture = fixture(&app).await?;
    let reference = format!("AD-FM-{}", app::support::FormatHelper::random_string(8));
    let order = pending_order(&reference, fixture.repository.id.clone()).await?;

    let body = json!({
        "originalPartnerReferenceNo": reference,
        "originalReferenceNo": reference,
        "latestTransactionStatus": "06",
        "amount": {"value": "100000.00", "currency": "IDR"},
    });
    let headers = signed_headers(&body, "/api/paprika/callback");

    send(&app, body, headers).await.assert_ok();

    let fresh = Order::find(order.id.clone()).await?.expect("order still exists");
    assert_eq!(fresh.status, Some(OrderStatus::Failed));

    Ok(())
}

#[laravel::test]
async fn paprika_callback_with_a_bad_signature_is_rejected(app: Application) -> laravel::Result<()> {
    let fixture = fixture(&app).await?;
    let reference = format!("AD-FM-{}", app::support::FormatHelper::random_string(8));
    let order = pending_order(&reference, fixture.repository.id.clone()).await?;

    let body = json!({
        "originalPartnerReferenceNo": reference,
        "originalReferenceNo": reference,
        "latestTransactionStatus": "00",
        "amount": {"value": "100000.00", "currency": "IDR"},
    });
    let mut headers = signed_headers(&body, "/api/paprika/callback");
    for header in &mut headers {
        if header.0 == "X-SIGNATURE" {
            header.1 = String::from("bm90LWEtcmVhbC1zaWduYXR1cmU=");
        }
    }

    let response = send(&app, body, headers).await;
    response.assert_status(401);

    let fresh = Order::find(order.id.clone()).await?.expect("order still exists");
    assert_eq!(fresh.status, Some(OrderStatus::Pending), "the order is untouched");

    Ok(())
}

#[laravel::test]
async fn paprika_callback_missing_order_returns_404(app: Application) -> laravel::Result<()> {
    let _fixture = fixture(&app).await?;

    let body = json!({
        "originalPartnerReferenceNo": "NONEXISTENT",
        "originalReferenceNo": "NONEXISTENT",
        "latestTransactionStatus": "00",
    });
    let headers = signed_headers(&body, "/api/paprika/callback");

    let response = send(&app, body, headers).await;
    response.assert_not_found();
    let payload: serde_json::Value = response.json();
    assert_eq!(payload["responseCode"], json!("4042601"));

    Ok(())
}

#[laravel::test]
async fn paprika_callback_with_an_unknown_bearer_token_is_unauthorized(app: Application) -> laravel::Result<()> {
    let _fixture = fixture(&app).await?;

    let body = json!({
        "originalPartnerReferenceNo": "AD-FM-0000000",
        "originalReferenceNo": "AD-FM-0000000",
        "latestTransactionStatus": "00",
    });
    let headers = signed_headers(&body, "/api/paprika/callback");
    let headers: Vec<(&'static str, String)> = headers
        .into_iter()
        .map(|(name, value)| {
            if name == "Authorization" {
                (name, String::from("Bearer unknown-token"))
            } else {
                (name, value)
            }
        })
        .collect();

    let response = send(&app, body, headers).await;
    response.assert_unauthorized();

    Ok(())
}

#[laravel::test]
async fn paprika_callback_with_stale_timestamp_is_rejected(app: Application) -> laravel::Result<()> {
    use sha2::Digest as _;

    let fixture = fixture(&app).await?;
    let reference = format!("AD-FM-{}", app::support::FormatHelper::random_string(8));
    let order = pending_order(&reference, fixture.repository.id.clone()).await?;

    let body = json!({
        "originalPartnerReferenceNo": reference,
        "originalReferenceNo": reference,
        "latestTransactionStatus": "00",
        "amount": {"value": "100000.00", "currency": "IDR"},
    });
    let now: jiff::Timestamp = laravel::now().into();
    let stale = jiff::Timestamp::from_second(now.as_second() - 3_600).unwrap();
    let timestamp = stale.strftime("%Y-%m-%dT%H:%M:%S%:z").to_string();
    let request_body = serde_json::to_string(&body).unwrap_or_default();
    let body_hash = hex::encode(sha2::Sha256::digest(request_body.as_bytes()));
    let string_to_sign = format!("POST:/api/paprika/callback:{BEARER}:{body_hash}:{timestamp}");
    let signature = {
        use hmac::Mac as _;
        let mut mac = hmac::Hmac::<sha2::Sha512>::new_from_slice(CLIENT_SECRET.as_bytes()).unwrap();
        mac.update(string_to_sign.as_bytes());
        base64_encode(&mac.finalize().into_bytes())
    };
    let headers = vec![
        ("Authorization", format!("Bearer {BEARER}")),
        ("X-SIGNATURE", signature),
        ("X-TIMESTAMP", timestamp),
        ("X-PARTNER-ID", CLIENT_KEY.to_owned()),
    ];

    let response = send(&app, body, headers).await;
    response.assert_unauthorized();

    let fresh = Order::find(order.id.clone()).await?.expect("order still exists");
    assert_eq!(fresh.status, Some(OrderStatus::Pending));

    Ok(())
}

#[laravel::test]
async fn paprika_callback_with_bad_signature_on_final_order_is_rejected(
    app: Application,
) -> laravel::Result<()> {
    let fixture = fixture(&app).await?;
    let reference = format!("AD-FM-{}", app::support::FormatHelper::random_string(8));
    let mut order = pending_order(&reference, fixture.repository.id.clone()).await?;
    laravel::model::update!(order {
        status: OrderStatus::Success,
    })
    .await?;

    let body = json!({
        "originalPartnerReferenceNo": reference,
        "originalReferenceNo": reference,
        "latestTransactionStatus": "06",
        "amount": {"value": "100000.00", "currency": "IDR"},
    });
    let mut headers = signed_headers(&body, "/api/paprika/callback");
    for header in &mut headers {
        if header.0 == "X-SIGNATURE" {
            header.1 = String::from("bm90LWEtcmVhbC1zaWduYXR1cmU=");
        }
    }

    let response = send(&app, body, headers).await;
    response.assert_unauthorized();

    let fresh = Order::find(order.id.clone()).await?.expect("order still exists");
    assert_eq!(fresh.status, Some(OrderStatus::Success));

    Ok(())
}
