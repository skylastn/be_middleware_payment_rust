//! Payout webhook and Paprika B2B access-token parity.
//!
//! The payout webhook is a Stripe-signed event that settles a `payouts` row;
//! the access-token handshake is an RSA-signed SNAP request that stores a
//! bearer token in Redis.

use app::enums::{PaymentModeType, TransferStatus};
use app::models::{PaymentGateway, PaymentRepository, Payout, PayoutHistory};
use laravel::model::create;
use laravel::testing::prelude::*;
use serde_json::json;

const CLIENT_SECRET: &str = "dGVzdC1jbGllbnQtc2VjcmV0";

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

async fn stripe_repository(secret: &str) -> laravel::Result<PaymentRepository> {
    let gateway = create!(PaymentGateway {
        id: uuid::Uuid::new_v4().to_string(),
        key: String::from("stripe"),
        name: String::from("Stripe"),
        description: String::from("Stripe"),
    })
    .await?;

    create!(PaymentRepository {
        id: uuid::Uuid::new_v4().to_string(),
        payment_gateway_id: gateway.id.clone(),
        key: Some(format!("stripe_{}", app::support::FormatHelper::random_string(8))),
        mode: PaymentModeType::Sandbox,
        value: json!({"stripe_secretkey": "sk_test", "stripe_webhooksecret": secret}),
    })
    .await
}

fn stripe_signature(body: &str, secret: &str) -> String {
    use hmac::Mac as _;

    let timestamp = jiff::Timestamp::now().as_second();
    let mut mac = hmac::Hmac::<sha2::Sha256>::new_from_slice(secret.as_bytes()).unwrap();
    mac.update(format!("{timestamp}.{body}").as_bytes());
    let signature = hex::encode(mac.finalize().into_bytes());

    format!("t={timestamp},v1={signature}")
}

async fn payout(reference: &str) -> laravel::Result<Payout> {
    create!(Payout {
        id: uuid::Uuid::new_v4().to_string(),
        amount: laravel::numeric::Decimal::from(10_000_i64),
        currency: String::from("myr"),
        gateway: app::enums::PayoutGateway::Stripe,
        status: String::from("pending"),
        reference: reference.to_owned(),
        internal_id: None,
        request: Some(json!({"callback_url": "https://merchant.invalid/payout"}).to_string()),
        response: None,
        callback: None,
        completed_at: None,
    })
    .await
}

#[laravel::test]
async fn payout_paid_marks_the_payout_success(_app: Application) -> laravel::Result<()> {
    let secret = format!("whsec_{}", app::support::FormatHelper::random_string(20));
    let _repository = stripe_repository(&secret).await?;

    let reference = format!("PO-{}", app::support::FormatHelper::random_string(10));
    let payout = payout(&reference).await?;

    let event = json!({
        "type": "payout.paid",
        "data": {"object": {"id": "po_1", "metadata": {"reference": reference}}},
    });
    let body = serde_json::to_string(&event).unwrap();

    let response = _app
        .post("/api/callback/payout/stripe")
        .header("Stripe-Signature", stripe_signature(&body, &secret))
        .body(body)
        .await;

    response.assert_ok();

    let fresh = Payout::find(payout.id.clone()).await?.expect("payout still exists");
    assert_eq!(fresh.status, "success");
    assert!(fresh.completed_at.is_some());
    assert!(fresh.callback.is_some());

    let history = PayoutHistory::query()
        .filter(PayoutHistory::payout_id.eq(payout.id.clone()))
        .get()
        .await?;
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].action, "webhook_success");
    assert_eq!(history[0].status, TransferStatus::Success.as_str());

    Ok(())
}

#[laravel::test]
async fn payout_failed_marks_the_payout_failed(_app: Application) -> laravel::Result<()> {
    let secret = format!("whsec_{}", app::support::FormatHelper::random_string(20));
    let _repository = stripe_repository(&secret).await?;

    let reference = format!("PO-{}", app::support::FormatHelper::random_string(10));
    let payout = payout(&reference).await?;

    let event = json!({
        "type": "payout.failed",
        "data": {"object": {"metadata": {"reference": reference}}},
    });
    let body = serde_json::to_string(&event).unwrap();

    _app.post("/api/callback/payout/stripe")
        .header("Stripe-Signature", stripe_signature(&body, &secret))
        .body(body)
        .await
        .assert_ok();

    let fresh = Payout::find(payout.id.clone()).await?.expect("payout still exists");
    assert_eq!(fresh.status, "failed");

    Ok(())
}

#[laravel::test]
async fn payout_webhook_with_a_bad_signature_is_rejected(_app: Application) -> laravel::Result<()> {
    let secret = format!("whsec_{}", app::support::FormatHelper::random_string(20));
    let _repository = stripe_repository(&secret).await?;

    let reference = format!("PO-{}", app::support::FormatHelper::random_string(10));
    let payout = payout(&reference).await?;

    let event = json!({"type": "payout.paid", "data": {"object": {"metadata": {"reference": reference}}}});
    let body = serde_json::to_string(&event).unwrap();

    let response = _app
        .post("/api/callback/payout/stripe")
        .header("Stripe-Signature", "t=1,v1=deadbeef")
        .body(body)
        .await;

    response.assert_status(400);

    let fresh = Payout::find(payout.id.clone()).await?.expect("payout still exists");
    assert_eq!(fresh.status, "pending", "the payout is untouched");

    Ok(())
}

#[laravel::test]
async fn payout_webhook_for_an_unknown_reference_is_rejected(_app: Application) -> laravel::Result<()> {
    let secret = format!("whsec_{}", app::support::FormatHelper::random_string(20));
    let _repository = stripe_repository(&secret).await?;

    let event = json!({
        "type": "payout.paid",
        "data": {"object": {"metadata": {"reference": "PO-DOES-NOT-EXIST"}}},
    });
    let body = serde_json::to_string(&event).unwrap();

    let response = _app
        .post("/api/callback/payout/stripe")
        .header("Stripe-Signature", stripe_signature(&body, &secret))
        .body(body)
        .await;

    response.assert_status(400);

    Ok(())
}

#[laravel::test]
async fn paprika_access_token_is_issued_for_a_valid_handshake(_app: Application) -> laravel::Result<()> {
    let keys = generate_keys();
    let client_key = format!("paprika-client-{}", app::support::FormatHelper::random_string(8));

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
            "api_key_paprika": client_key,
            "api_client": client_key,
            "api_secret": CLIENT_SECRET,
            "public_key_paprika": keys.public_pem,
            "private_key": keys.private_pem,
        }),
    })
    .await?;

    let timestamp: jiff::Timestamp = laravel::now().into();
    let timestamp = timestamp.strftime("%Y-%m-%dT%H:%M:%S%:z").to_string();

    let signature = {
        use base64::Engine as _;

        let key = openssl::pkey::PKey::private_key_from_pem(keys.private_pem.as_bytes()).unwrap();
        let mut signer = openssl::sign::Signer::new(openssl::hash::MessageDigest::sha256(), &key).unwrap();
        signer.update(format!("{client_key}|{timestamp}").as_bytes()).unwrap();
        base64::engine::general_purpose::STANDARD.encode(signer.sign_to_vec().unwrap())
    };

    let response = _app
        .post("/api/paprika/snap/v1.0/access-token/b2b")
        .header("X-CLIENT-KEY", client_key.clone())
        .header("X-TIMESTAMP", timestamp.clone())
        .header("X-SIGNATURE", signature)
        .json(json!({"grantType": "client_credentials"}))
        .await;

    response.assert_ok();
    let body: serde_json::Value = response.json();
    assert_eq!(body["responseCode"], json!("2007300"));
    assert_eq!(body["tokenType"], json!("Bearer"));
    assert_eq!(body["expiresIn"], json!("900"));
    let access_token = body["accessToken"].as_str().expect("access token");
    assert_eq!(access_token.len(), 64, "32 random bytes, hex encoded");

    // The token is stored in Redis, as the callback expects.
    let stored = app::services::RedisService::get_snap_access_token(access_token).await?;
    assert_eq!(
        stored.and_then(|value| value["client_key"].as_str().map(str::to_owned)),
        Some(client_key)
    );

    Ok(())
}

#[laravel::test]
async fn paprika_access_token_rejects_a_bad_signature(_app: Application) -> laravel::Result<()> {
    let keys = generate_keys();
    let client_key = format!("paprika-client-{}", app::support::FormatHelper::random_string(8));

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
        value: json!({"api_key_paprika": client_key, "public_key_paprika": keys.public_pem}),
    })
    .await?;

    let timestamp: jiff::Timestamp = laravel::now().into();
    let response = _app
        .post("/api/paprika/snap/v1.0/access-token/b2b")
        .header("X-CLIENT-KEY", client_key)
        .header("X-TIMESTAMP", timestamp.strftime("%Y-%m-%dT%H:%M:%S%:z").to_string())
        .header("X-SIGNATURE", "bm90LWEtc2lnbmF0dXJl")
        .json(json!({"grantType": "client_credentials"}))
        .await;

    response.assert_unauthorized();
    let body: serde_json::Value = response.json();
    assert_eq!(body["responseCode"], json!("4017300"));

    Ok(())
}

#[laravel::test]
async fn paprika_access_token_requires_the_headers(_app: Application) {
    let response = _app
        .post("/api/paprika/snap/v1.0/access-token/b2b")
        .json(json!({"grantType": "client_credentials"}))
        .await;

    response.assert_status(400);
    let body: serde_json::Value = response.json();
    assert_eq!(body["responseCode"], json!("4007302"));
}

#[laravel::test]
async fn paprika_access_token_requires_client_credentials(_app: Application) -> laravel::Result<()> {
    let keys = generate_keys();
    let client_key = format!("paprika-client-{}", app::support::FormatHelper::random_string(8));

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
        value: json!({"api_key_paprika": client_key, "public_key_paprika": keys.public_pem}),
    })
    .await?;

    let timestamp: jiff::Timestamp = laravel::now().into();
    let response = _app
        .post("/api/paprika/snap/v1.0/access-token/b2b")
        .header("X-CLIENT-KEY", client_key)
        .header("X-TIMESTAMP", timestamp.strftime("%Y-%m-%dT%H:%M:%S%:z").to_string())
        .header("X-SIGNATURE", "bm90LWEtc2lnbmF0dXJl")
        .json(json!({"grantType": "password"}))
        .await;

    response.assert_status(400);
    let body: serde_json::Value = response.json();
    assert_eq!(body["responseCode"], json!("4007301"));

    Ok(())
}
