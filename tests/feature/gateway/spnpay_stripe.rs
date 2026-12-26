//! SPNPay and Stripe adapter parity.

use crate::common;

use app::enums::{OrderStatus, PaymentModeType, SurchargeMode};
use app::models::{PaymentGateway, PaymentRepository, Project};
use app::services::payment::gateway::stripe::{resolve_surcharge, to_smallest_unit};
use laravel::http::client;
use laravel::model::create;
use laravel::testing::prelude::*;
use serde_json::json;

async fn project(_app: &Application, project_type: &str, slug: &str) -> laravel::Result<Project> {
    create!(Project {
        name: String::from("Adapter Test"),
        r#type: project_type.to_owned(),
        key: String::from("key"),
        slug: slug.to_owned(),
        secure: String::from("secure"),
        value: format!("token-{}", app::support::FormatHelper::random_string(20)),
        callback: String::from("https://merchant.invalid/callback"),
    })
    .await
}

async fn repository(gateway_key: &str, value: serde_json::Value) -> laravel::Result<PaymentRepository> {
    let gateway = create!(PaymentGateway {
        id: uuid::Uuid::new_v4().to_string(),
        key: gateway_key.to_owned(),
        name: gateway_key.to_owned(),
        description: gateway_key.to_owned(),
    })
    .await?;

    create!(PaymentRepository {
        id: uuid::Uuid::new_v4().to_string(),
        payment_gateway_id: gateway.id.clone(),
        key: Some(format!("{gateway_key}_{}", app::support::FormatHelper::random_string(8))),
        mode: PaymentModeType::Sandbox,
        value,
    })
    .await
}

fn project_type() -> String {
    format!("PT{}", app::support::FormatHelper::random_string(6).to_uppercase())
}

#[laravel::test]
async fn spnpay_creates_a_checkout_link_and_a_redis_token(_app: Application) -> laravel::Result<()> {
    let project_type = project_type();
    let project = project(&_app, &project_type, "spnpay").await?;

    let request = app::models::request::payment::OrderRequest {
        merchant_order_id: format!("M-{}", app::support::FormatHelper::random_string(8)),
        amount: 12000.0,
        first_name: Some(String::from("Andi")),
        last_name: Some(String::from("Setiawan")),
        ..Default::default()
    };
    let (order, result) = app::services::payment::gateway::spnpay::create_order(&project, &request).await.unwrap();

    assert_eq!(result.message, "Success Create Order SPNPay");
    let link = result.link.expect("a checkout link");
    assert!(link.contains("/home?token="), "{link}");
    assert!(link.contains(&format!("reference={}", order.reference)));
    assert_eq!(order.status, Some(OrderStatus::Pending));
    assert_eq!(order.url.as_deref(), Some(link.as_str()));
    assert!(order.expired_at.is_some());
    assert_eq!(order.amount.to_f64(), Some(12000.0));

    // The token in the link exists in Redis and points at the order's reference.
    let token = link.split("token=").nth(1).and_then(|rest| rest.split('&').next()).unwrap();
    let stored = app::services::RedisService::get_payment_token(token).await?.expect("stored token");
    assert_eq!(stored["reference"], json!(order.reference));
    assert_eq!(stored["project_id"], json!(project.id));

    Ok(())
}

#[laravel::test]
async fn spnpay_uses_the_detail_page_when_a_method_is_chosen(_app: Application) -> laravel::Result<()> {
    let project_type = project_type();
    let project = project(&_app, &project_type, "spnpay").await?;

    let request = app::models::request::payment::OrderRequest {
        merchant_order_id: format!("M-{}", app::support::FormatHelper::random_string(8)),
        amount: 5000.0,
        payment_method: Some(String::from("BCAVA")),
        ..Default::default()
    };
    let (_order, result) = app::services::payment::gateway::spnpay::create_order(&project, &request).await.unwrap();

    assert!(
        result.link.unwrap_or_default().contains("/detailpayment?token="),
        "a chosen method goes straight to the detail page"
    );

    Ok(())
}

#[laravel::test]
async fn stripe_hosted_checkout_creates_a_session(_app: Application) -> laravel::Result<()> {
    let repository = repository(
        "stripe",
        json!({"stripe_secretkey": "sk_test", "stripe_publishablekey": "pk_test"}),
    )
    .await?;
    let project_type = project_type();
    let project = project(&_app, &project_type, "stripe").await?;

    let _lock = common::http_lock().await;
    let _http = client::fake().with(
        "api.stripe.com/v1/checkout/sessions",
        json!({"id": "cs_test_1", "url": "https://checkout.stripe.invalid/cs_test_1", "status": "open"}),
    );

    // Rows survive between runs in the shared test database, so the test
    // names its repository instead of relying on a global lookup.
    let request = app::models::request::payment::OrderRequest {
        payment_repository_id: Some(repository.id.clone()),
        merchant_order_id: format!("M-{}", app::support::FormatHelper::random_string(8)),
        amount: 100.0,
        product_details: Some(String::from("Test item")),
        email: Some(String::from("buyer@example.test")),
        ..Default::default()
    };
    let (order, result) = app::services::payment::gateway::stripe::create_order(&project, &request).await.unwrap();

    assert_eq!(result.message, "Success Create Order");
    assert_eq!(
        result.link.as_deref(),
        Some("https://checkout.stripe.invalid/cs_test_1")
    );
    assert_eq!(order.url.as_deref(), Some("https://checkout.stripe.invalid/cs_test_1"));
    assert_eq!(order.status, Some(OrderStatus::Pending));
    assert_eq!(result.data["publishable_key"], json!("pk_test"));

    Ok(())
}

#[laravel::test]
async fn stripe_rejects_a_missing_secret(_app: Application) -> laravel::Result<()> {
    let repository = repository("stripe", json!({"stripe_publishablekey": "pk_test"})).await?;
    let project_type = project_type();
    let project = project(&_app, &project_type, "stripe").await?;

    let request = app::models::request::payment::OrderRequest {
        payment_repository_id: Some(repository.id.clone()),
        merchant_order_id: String::from("M-1"),
        amount: 10.0,
        ..Default::default()
    };
    let error = app::services::payment::gateway::stripe::create_order(&project, &request)
        .await
        .unwrap_err();

    assert_eq!(error.message, "Stripe Secret Key Not Configured");

    Ok(())
}

#[test]
fn smallest_unit_respects_zero_decimal_currencies() {
    assert_eq!(to_smallest_unit(150.0, "myr"), 15_000);
    assert_eq!(to_smallest_unit(150.5, "idr"), 15_050);
    assert_eq!(to_smallest_unit(150.0, "jpy"), 150);
    assert_eq!(to_smallest_unit(150.0, "JPY"), 150);
}

#[laravel::test]
async fn surcharge_grosses_up_the_amount(_app: Application) -> laravel::Result<()> {
    // 1000 IDR at 2.9% + 2000 fixed: gross = ceil((1000 + 2000) / 0.971).
    let repository = repository("stripe", json!({})).await?;
    let surcharge = resolve_surcharge(&json!({}), &repository, 1000.0, "idr");

    assert_eq!(surcharge.mode, SurchargeMode::MiddlewareCalc);
    assert!(surcharge.fee_amount > 0);
    assert_eq!(surcharge.gross_amount, to_smallest_unit(1000.0, "idr") + surcharge.fee_amount);
    assert_eq!(surcharge.label, "Processing Fee");

    Ok(())
}

#[laravel::test]
async fn surcharge_can_be_disabled_or_left_to_stripe(_app: Application) -> laravel::Result<()> {
    let repository = repository("stripe", json!({})).await?;

    let disabled = resolve_surcharge(&json!({"surcharge_mode": "none"}), &repository, 100.0, "myr");
    assert_eq!(disabled.mode, SurchargeMode::None);
    assert_eq!(disabled.fee_amount, 0);

    let automatic = resolve_surcharge(&json!({"surchargeMode": "stripe"}), &repository, 100.0, "myr");
    assert_eq!(automatic.mode, SurchargeMode::StripeAutomatic);
    assert_eq!(automatic.gross_amount, 10_000);

    Ok(())
}

#[laravel::test]
async fn surcharge_reads_the_repository_and_the_request(_app: Application) -> laravel::Result<()> {
    // The repository sets the defaults, the request overrides them.
    let repository = repository(
        "stripe",
        json!({"surcharge_percent": 5, "surcharge_fixed": 2, "surcharge_label": "Fee"}),
    )
    .await?;

    let surcharge = resolve_surcharge(&json!({}), &repository, 100.0, "myr");
    assert_eq!(surcharge.label, "Fee");

    let overridden = resolve_surcharge(&json!({"surcharge_label": "Custom"}), &repository, 100.0, "myr");
    assert_eq!(overridden.label, "Custom");

    Ok(())
}

/// The surcharge calculator matches `StripeService::resolveSurcharge`.
///
/// The expected numbers come from running the PHP method with the same
/// inputs and the default repository configuration.
#[laravel::test]
async fn the_surcharge_calculator_matches_php(_app: Application) -> laravel::Result<()> {
    use app::services::payment::gateway::stripe::resolve_surcharge;
    use laravel::model::create;
    use serde_json::json;

    let gateway = create!(app::models::PaymentGateway {
        id: uuid::Uuid::new_v4().to_string(),
        key: String::from("stripe"),
        name: String::from("Stripe"),
        description: String::from("Stripe"),
    })
    .await?;
    let repository = create!(app::models::PaymentRepository {
        id: uuid::Uuid::new_v4().to_string(),
        payment_gateway_id: gateway.id,
        key: None,
        mode: app::enums::PaymentModeType::Sandbox,
        value: json!({}),
    })
    .await?;

    // (currency, amount) -> (fee in the smallest unit, gross, raw fee)
    let cases = [
        ("IDR", 10_000.0, 235_900, 1_235_900, 2_359.0),
        ("USD", 100.0, 400, 10_400, 4.0),
        ("MYR", 50.0, 300, 5_300, 3.0),
        ("SGD", 25.0, 200, 2_700, 2.0),
    ];

    for (currency, amount, fee, gross, raw) in cases {
        let surcharge = resolve_surcharge(&json!({}), &repository, amount, currency);
        assert_eq!(surcharge.fee_amount, fee, "{currency} fee");
        assert_eq!(surcharge.gross_amount, gross, "{currency} gross");
        assert_eq!(surcharge.fee_amount_raw, raw, "{currency} raw fee");
    }

    Ok(())
}
