//! Merchant order endpoints (`/api/order/*`) behind the project token.

use crate::common;

use app::enums::{OrderStatus, PaymentModeType};
use app::models::{Order, PaymentGateway, PaymentRepository, Project};
use laravel::http::client;
use laravel::model::create;
use laravel::testing::prelude::*;
use serde_json::json;

struct Fixture {
    project_id: i64,
    project_value: String,
}

async fn fixture(_app: &Application, project_type: &str) -> laravel::Result<Fixture> {
    let value = format!("token-{}", app::support::FormatHelper::random_string(20));
    let project = create!(Project {
        name: String::from("Order Test"),
        r#type: project_type.to_owned(),
        key: String::from("key"),
        slug: String::from("xendit"),
        secure: String::from("secure"),
        value: value.clone(),
        callback: String::from("https://merchant.invalid/callback"),
    })
    .await?;

    Ok(Fixture {
        project_id: project.id,
        project_value: value,
    })
}

async fn order(project_type: &str, status: OrderStatus, amount: i64) -> laravel::Result<Order> {
    create!(Order {
        id: format!("{}-{}", chrono::Utc::now().format("%Y%m%d"), app::support::FormatHelper::random_string(5)),
        payment_repository_id: None,
        r#type: project_type.to_owned(),
        reference: format!("{project_type}-{}", app::support::FormatHelper::random_string(10)),
        name: Some(String::from("Customer")),
        payment_method: Some(String::from("VA")),
        amount: laravel::numeric::Decimal::from(amount),
        expired_at: None,
        value: None,
        address: None,
        phone: None,
        status: Some(status),
        mode: PaymentModeType::Sandbox,
        email: Some(String::from("customer@example.test")),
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

#[laravel::test]
async fn the_project_token_is_required(_app: Application) {
    _app.get("/api/order").await.assert_unauthorized();

    _app.get("/api/order")
        .header("Token", "not-a-real-token")
        .await
        .assert_unauthorized();
}

#[laravel::test]
async fn orders_are_listed_only_for_the_token_project(_app: Application) -> laravel::Result<()> {
    let project_type = format!("PT{}", app::support::FormatHelper::random_string(6).to_uppercase());
    let fixture = fixture(&_app, &project_type).await?;

    let visible = order(&project_type, OrderStatus::Success, 1000).await?;
    let other_type = format!("OT{}", app::support::FormatHelper::random_string(6).to_uppercase());
    let hidden = order(&other_type, OrderStatus::Success, 1000).await?;

    let response = _app.get("/api/order").header("Token", &fixture.project_value).await;
    response.assert_ok();

    let body: serde_json::Value = response.json();
    assert_eq!(body["status"], json!(true));
    let rows = body["data"].as_array().expect("data is a list");
    assert!(rows.iter().any(|row| row["id"] == json!(visible.id)));
    assert!(!rows.iter().any(|row| row["id"] == json!(hidden.id)));

    Ok(())
}

#[laravel::test]
async fn order_detail_requires_a_matching_reference(_app: Application) -> laravel::Result<()> {
    let project_type = format!("PT{}", app::support::FormatHelper::random_string(6).to_uppercase());
    let fixture = fixture(&_app, &project_type).await?;
    let order = order(&project_type, OrderStatus::Pending, 500).await?;

    let response = _app
        .get(format!("/api/order/detail?reference={}", order.reference))
        .header("Token", &fixture.project_value)
        .await;
    response.assert_ok();
    let body: serde_json::Value = response.json();
    assert_eq!(body["data"]["id"], json!(order.id));

    let missing = _app
        .get("/api/order/detail?reference=UNKNOWN-REF")
        .header("Token", &fixture.project_value)
        .await;
    // The PHP app answers 400 with the "Unknown Order" message.
    missing.assert_status(400);
    let body: serde_json::Value = missing.json();
    assert_eq!(body["message"], json!("Unknown Order"));

    Ok(())
}

#[laravel::test]
async fn order_summary_aggregates_the_project_orders(_app: Application) -> laravel::Result<()> {
    let project_type = format!("PT{}", app::support::FormatHelper::random_string(6).to_uppercase());
    let fixture = fixture(&_app, &project_type).await?;

    order(&project_type, OrderStatus::Success, 1500).await?;
    order(&project_type, OrderStatus::Failed, 500).await?;

    let response = _app.get("/api/order/summary").header("Token", &fixture.project_value).await;
    response.assert_ok();

    let body: serde_json::Value = response.json();
    assert_eq!(body["data"]["total_orders"], json!(2));
    assert_eq!(body["data"]["total_amount"], json!(2000.0));
    assert_eq!(body["data"]["status_breakdown"]["SUCCESS"]["count"], json!(1));

    Ok(())
}

#[laravel::test]
async fn creating_an_order_calls_the_xendit_adapter(_app: Application) -> laravel::Result<()> {
    // A Xendit repository with a secret key, and a faked invoice response.
    let gateway = create!(PaymentGateway {
        id: uuid::Uuid::new_v4().to_string(),
        key: String::from("xendit"),
        name: String::from("Xendit"),
        description: String::from("Xendit"),
    })
    .await?;
    create!(PaymentRepository {
        id: uuid::Uuid::new_v4().to_string(),
        payment_gateway_id: gateway.id.clone(),
        key: Some(format!("xendit_{}", app::support::FormatHelper::random_string(8))),
        mode: PaymentModeType::Sandbox,
        value: json!({"xendit_secretkey": "xnd_development"}),
    })
    .await?;

    let project_type = format!("PT{}", app::support::FormatHelper::random_string(6).to_uppercase());
    let fixture = fixture(&_app, &project_type).await?;

    let _lock = common::http_lock().await;
    let _http = client::fake().with(
        "api.xendit.co/*",
        json!({"id": "inv_1", "invoice_url": "https://checkout.xendit.invalid/inv_1", "status": "PENDING"}),
    );

    let response = _app
        .post("/api/order/create")
        .header("Token", &fixture.project_value)
        .json(json!({
            "merchantOrderId": format!("M-{}", app::support::FormatHelper::random_string(8)),
            "paymentAmount": 10000,
            "productDetails": "Test order",
            "email": "buyer@example.test",
            "firstName": "Test",
            "lastName": "Buyer",
        }))
        .await;

    response.assert_ok();
    let body: serde_json::Value = response.json();
    assert_eq!(body["data"]["message"], json!("Success Create Order"));
    assert_eq!(
        body["data"]["link"],
        json!("https://checkout.xendit.invalid/inv_1")
    );

    // The order is stored with the gateway's URL and the repository id.
    let stored = Order::query()
        .filter(Order::r#type.eq(project_type.as_str()))
        .order_by(Order::created_at.desc())
        .first()
        .await?
        .expect("the order was stored");
    assert_eq!(stored.url.as_deref(), Some("https://checkout.xendit.invalid/inv_1"));
    assert!(stored.payment_repository_id.is_some());

    Ok(())
}

#[laravel::test]
async fn creating_an_order_without_a_repository_secret_is_rejected(_app: Application) -> laravel::Result<()> {
    let project_type = format!("PT{}", app::support::FormatHelper::random_string(6).to_uppercase());
    let fixture = fixture(&_app, &project_type).await?;
    let log_table = app::http::controllers::admin::project_log_controller::ensure_log_table(fixture.project_id).await?;

    let response = _app
        .post("/api/order/create")
        .header("Token", &fixture.project_value)
        .json(json!({"merchantOrderId": "M-NOSECRET", "paymentAmount": 1000}))
        .await;

    response.assert_status(400);
    let body: serde_json::Value = response.json();
    assert_eq!(body["status"], json!(false));

    let count = laravel::db::table(log_table.as_str())
        .filter(laravel::db::col("key").eq("error_create_order"))
        .count()
        .await?;
    let db = laravel::db::default_connection()?;
    let drop_sql = format!("DROP TABLE IF EXISTS {log_table}");
    let _ = db.query(laravel::db::AssertSqlSafe(drop_sql)).statement().await;
    assert_eq!(count, 1);

    Ok(())
}

/// A second request for the same reference is rejected while the first runs.
///
/// The guard is `lock:order:create:{type}:{reference}` in Redis for 30 seconds,
/// the same key the PHP controller uses.
#[laravel::test]
async fn a_duplicate_order_request_is_rejected(_app: Application) -> laravel::Result<()> {
    let project_type = format!("DQ{}", app::support::FormatHelper::random_string(6).to_uppercase());
    let fixture = fixture(&_app, &project_type).await?;
    let reference = format!("{project_type}-DUP-{}", app::support::FormatHelper::random_string(8));

    // Another request already holds the lock.
    let lock_key = format!("lock:order:create:{project_type}:{reference}");
    assert!(app::services::RedisService::lock(&lock_key, 30).await);

    let rejected = _app
        .post("/api/order/create")
        .header("Token", &fixture.project_value)
        .json(json!({
            "reference": reference,
            "merchantOrderId": "M-DUP",
            "paymentAmount": 1000,
            "paymentMethod": "VA",
        }))
        .await;

    let _ = app::services::RedisService::unlock(&lock_key).await;

    // The PHP helper always answers HTTP 400 with code 409 inside.
    rejected.assert_status(400);
    let body: serde_json::Value = rejected.json();
    assert_eq!(body["code"], json!(409));
    assert_eq!(body["message"], json!("Duplicate Order Request"));
    assert_eq!(
        body["data"],
        json!("Duplicate order request detected. Please wait a few seconds before retrying.")
    );

    Ok(())
}
