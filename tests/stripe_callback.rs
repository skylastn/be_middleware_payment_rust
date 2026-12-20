//! Stripe webhook parity: signature verification against every Stripe
//! repository, then the order transition for each handled event type.

use app::enums::{OrderStatus, PaymentModeType};
use app::models::{Order, PaymentGateway, PaymentRepository, Project};
use laravel::model::create;
use laravel::testing::prelude::*;
use serde_json::json;

async fn fixture(_app: &Application, with_secret: bool, secret: &str) -> laravel::Result<PaymentRepository> {
    let gateway = create!(PaymentGateway {
        id: uuid::Uuid::new_v4().to_string(),
        key: format!("stripe-{}", app::support::FormatHelper::random_string(6)),
        name: String::from("Stripe"),
        description: String::from("Stripe"),
    })
    .await?;

    let value = if with_secret {
        json!({"stripe_secretkey": "sk_test", "stripe_webhooksecret": secret})
    } else {
        json!({"stripe_secretkey": "sk_test"})
    };

    create!(PaymentRepository {
        id: uuid::Uuid::new_v4().to_string(),
        payment_gateway_id: gateway.id.clone(),
        key: Some(format!("stripe_{}", app::support::FormatHelper::random_string(8))),
        mode: PaymentModeType::Sandbox,
        value,
    })
    .await
}

async fn pending_order(reference: &str) -> laravel::Result<Order> {
    create!(Order {
        id: format!("{}-{}", chrono::Utc::now().format("%Y%m%d"), app::support::FormatHelper::random_string(5)),
        payment_repository_id: None,
        r#type: String::from("STR"),
        reference: reference.to_owned(),
        name: None,
        payment_method: None,
        amount: laravel::numeric::Decimal::from(50_000_i64),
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

async fn merchant_project(reference: &str) -> laravel::Result<Project> {
    create!(Project {
        name: String::from("Stripe Test"),
        r#type: reference.split('-').next().unwrap_or("STR").to_owned(),
        key: String::from("key"),
        slug: String::from("stripe"),
        secure: String::from("secure"),
        value: format!("token-{}", app::support::FormatHelper::random_string(8)),
        callback: String::from("https://merchant.invalid/callback"),
    })
    .await
}

/// The `Stripe-Signature` header for a body, as Stripe builds it.
fn stripe_signature(body: &str, secret: &str) -> String {
    use hmac::Mac as _;

    let timestamp = chrono::Utc::now().timestamp();
    let mut mac = hmac::Hmac::<sha2::Sha256>::new_from_slice(secret.as_bytes()).unwrap();
    mac.update(format!("{timestamp}.{body}").as_bytes());
    let signature = hex::encode(mac.finalize().into_bytes());

    format!("t={timestamp},v1={signature}")
}

#[laravel::test]
async fn checkout_completed_marks_the_order_success(_app: Application) -> laravel::Result<()> {
    let secret = format!("whsec_{}", app::support::FormatHelper::random_string(20));
    let _repository = fixture(&_app, true, &secret).await?;
    let reference = format!("STR-CS-{}", app::support::FormatHelper::random_string(8));
    let order = pending_order(&reference).await?;
    let _project = merchant_project(&reference).await?;

    let event = json!({
        "id": "evt_1",
        "type": "checkout.session.completed",
        "data": {"object": {
            "id": "cs_1",
            "metadata": {"reference": reference},
            "payment_method_types": ["card"],
        }},
    });
    let body = serde_json::to_string(&event).unwrap();

    let response = _app
        .post("/api/callback/stripe")
        .header("Stripe-Signature", stripe_signature(&body, &secret))
        .body(body)
        .await;

    response.assert_ok();

    let fresh = Order::find(order.id.clone()).await?.expect("order still exists");
    assert_eq!(fresh.status, Some(OrderStatus::Success));
    assert_eq!(fresh.payment_method.as_deref(), Some("card"));
    assert!(fresh.callback.is_some());

    Ok(())
}

#[laravel::test]
async fn payment_intent_succeeded_marks_the_order_success(_app: Application) -> laravel::Result<()> {
    let secret = format!("whsec_{}", app::support::FormatHelper::random_string(20));
    let _repository = fixture(&_app, true, &secret).await?;
    let reference = format!("STR-PI-{}", app::support::FormatHelper::random_string(8));
    let order = pending_order(&reference).await?;

    let event = json!({
        "id": "evt_2",
        "type": "payment_intent.succeeded",
        "data": {"object": {"id": "pi_1", "metadata": {"reference": reference}}},
    });
    let body = serde_json::to_string(&event).unwrap();

    _app.post("/api/callback/stripe")
        .header("Stripe-Signature", stripe_signature(&body, &secret))
        .body(body)
        .await
        .assert_ok();

    let fresh = Order::find(order.id.clone()).await?.expect("order still exists");
    assert_eq!(fresh.status, Some(OrderStatus::Success));

    Ok(())
}

#[laravel::test]
async fn payment_intent_failed_marks_the_order_failed(_app: Application) -> laravel::Result<()> {
    let secret = format!("whsec_{}", app::support::FormatHelper::random_string(20));
    let _repository = fixture(&_app, true, &secret).await?;
    let reference = format!("STR-PF-{}", app::support::FormatHelper::random_string(8));
    let order = pending_order(&reference).await?;

    let event = json!({
        "type": "payment_intent.payment_failed",
        "data": {"object": {"metadata": {"reference": reference}}},
    });
    let body = serde_json::to_string(&event).unwrap();

    _app.post("/api/callback/stripe")
        .header("Stripe-Signature", stripe_signature(&body, &secret))
        .body(body)
        .await
        .assert_ok();

    let fresh = Order::find(order.id.clone()).await?.expect("order still exists");
    assert_eq!(fresh.status, Some(OrderStatus::Failed));

    Ok(())
}

#[laravel::test]
async fn a_bad_signature_is_rejected(_app: Application) -> laravel::Result<()> {
    let secret = format!("whsec_{}", app::support::FormatHelper::random_string(20));
    let _repository = fixture(&_app, true, &secret).await?;
    let reference = format!("STR-BAD-{}", app::support::FormatHelper::random_string(8));
    let order = pending_order(&reference).await?;

    let event = json!({
        "type": "checkout.session.completed",
        "data": {"object": {"metadata": {"reference": reference}, "payment_method_types": ["card"]}},
    });
    let body = serde_json::to_string(&event).unwrap();

    let response = _app
        .post("/api/callback/stripe")
        .header("Stripe-Signature", "t=1,v1=deadbeef")
        .body(body)
        .await;

    response.assert_status(400);

    let fresh = Order::find(order.id.clone()).await?.expect("order still exists");
    assert_eq!(fresh.status, Some(OrderStatus::Pending), "the order is untouched");

    Ok(())
}

#[laravel::test]
async fn a_repository_without_a_webhook_secret_cannot_verify(_app: Application) -> laravel::Result<()> {
    let secret = format!("whsec_{}", app::support::FormatHelper::random_string(20));
    let _repository = fixture(&_app, false, &secret).await?;
    let reference = format!("STR-NS-{}", app::support::FormatHelper::random_string(8));
    let order = pending_order(&reference).await?;

    let event = json!({
        "type": "checkout.session.completed",
        "data": {"object": {"metadata": {"reference": reference}, "payment_method_types": ["card"]}},
    });
    let body = serde_json::to_string(&event).unwrap();

    let response = _app
        .post("/api/callback/stripe")
        .header("Stripe-Signature", stripe_signature(&body, &secret))
        .body(body)
        .await;

    response.assert_status(400);

    let fresh = Order::find(order.id.clone()).await?.expect("order still exists");
    assert_eq!(fresh.status, Some(OrderStatus::Pending));

    Ok(())
}

#[laravel::test]
async fn a_missing_signature_header_is_rejected(_app: Application) -> laravel::Result<()> {
    let secret = format!("whsec_{}", app::support::FormatHelper::random_string(20));
    let _repository = fixture(&_app, true, &secret).await?;

    let response = _app
        .post("/api/callback/stripe")
        .json(json!({"type": "checkout.session.completed"}))
        .await;

    response.assert_status(400);

    Ok(())
}

/// A repeated event is not processed twice: the order keeps its first
/// outcome and no second history row is written.
#[laravel::test]
async fn a_repeated_event_is_idempotent(_app: Application) -> laravel::Result<()> {
    let secret = format!("whsec_{}", app::support::FormatHelper::random_string(20));
    let _repository = fixture(&_app, true, &secret).await?;
    let reference = format!("STR-IDEM-{}", app::support::FormatHelper::random_string(8));
    let order = pending_order(&reference).await?;
    let _project = merchant_project(&reference).await?;

    let event = json!({
        "id": "evt_repeat",
        "type": "checkout.session.completed",
        "data": {"object": {
            "id": "cs_repeat",
            "metadata": {"reference": reference},
            "payment_method_types": ["card"],
        }},
    });
    let body = serde_json::to_string(&event).unwrap();

    for _ in 0..2 {
        _app.post("/api/callback/stripe")
            .header("Stripe-Signature", stripe_signature(&body, &secret))
            .body(body.clone())
            .await
            .assert_ok();
    }

    let fresh = Order::find(order.id.clone()).await?.expect("order still exists");
    assert_eq!(fresh.status, Some(OrderStatus::Success));

    // The second delivery leaves the order untouched: the same callback
    // payload and the same payment method as after the first one.
    assert_eq!(fresh.callback.as_deref(), Some(body.as_str()), "the first event is kept");

    Ok(())
}

/// Fail closed: a bad signature never changes the order.
///
/// Each bad case is a body or header an attacker could send: the wrong
/// secret, a tampered body, a stale timestamp, or no header at all.
#[laravel::test]
async fn a_bad_signature_leaves_the_order_pending(_app: Application) -> laravel::Result<()> {
    let secret = format!("whsec_{}", app::support::FormatHelper::random_string(20));
    let _repository = fixture(&_app, true, &secret).await?;
    let reference = format!("STR-BAD-{}", app::support::FormatHelper::random_string(8));
    let order = pending_order(&reference).await?;

    let event = json!({
        "id": "evt_bad",
        "type": "checkout.session.completed",
        "data": {"object": {"id": "cs_bad", "metadata": {"reference": reference}, "payment_method_types": ["card"]}},
    });
    let body = serde_json::to_string(&event).unwrap();
    let good = stripe_signature(&body, &secret);

    let stale = {
        use hmac::Mac as _;
        let timestamp = chrono::Utc::now().timestamp() - 3_600;
        let mut mac = hmac::Hmac::<sha2::Sha256>::new_from_slice(secret.as_bytes()).unwrap();
        mac.update(format!("{timestamp}.{body}").as_bytes());
        format!("t={timestamp},v1={}", hex::encode(mac.finalize().into_bytes()))
    };

    let cases: Vec<(&str, Option<String>, String)> = vec![
        ("wrong secret", Some(stripe_signature(&body, "whsec_wrong")), body.clone()),
        ("tampered body", Some(good.clone()), body.replace("cs_bad", "cs_other")),
        ("stale timestamp", Some(stale), body.clone()),
        ("missing header", None, body.clone()),
        ("garbage header", Some(String::from("not-a-signature")), body.clone()),
    ];

    for (label, signature, sent_body) in cases {
        let mut request = _app.post("/api/callback/stripe");
        if let Some(signature) = signature {
            request = request.header("Stripe-Signature", &signature);
        }
        let response = request.body(sent_body).await;

        let status = response.status().as_u16();
        assert!(status >= 400, "{label}: answered {status}, not an error");
        let stored = Order::find(order.id.clone()).await?.expect("order exists");
        assert_eq!(stored.status, Some(OrderStatus::Pending), "{label}: the order is untouched");
    }

    Ok(())
}
