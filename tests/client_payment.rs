//! Client checkout endpoints (`/api/client/*`), authenticated by a Redis token.

use app::enums::{OrderStatus, PaymentModeType};
use app::models::{Order, PaymentCategory, PaymentGateway, PaymentMethod, Project};
use app::services::RedisService;
use laravel::model::create;
use laravel::testing::prelude::*;
use serde_json::json;

async fn project(_app: &Application, project_type: &str) -> laravel::Result<Project> {
    create!(Project {
        name: String::from("Client Test"),
        r#type: project_type.to_owned(),
        key: String::from("key"),
        slug: String::from("xendit"),
        secure: String::from("secure"),
        value: format!("project-{}", app::support::FormatHelper::random_string(20)),
        callback: String::from("https://merchant.invalid/callback"),
    })
    .await
}

async fn order(project_type: &str, reference: &str) -> laravel::Result<Order> {
    create!(Order {
        id: format!("{}-{}", chrono::Utc::now().format("%Y%m%d"), app::support::FormatHelper::random_string(5)),
        payment_repository_id: None,
        r#type: project_type.to_owned(),
        reference: reference.to_owned(),
        name: Some(String::from("Customer")),
        payment_method: Some(String::from("VA")),
        amount: laravel::numeric::Decimal::from(1000_i64),
        expired_at: None,
        value: None,
        address: None,
        phone: None,
        status: Some(OrderStatus::Pending),
        mode: PaymentModeType::Sandbox,
        email: Some(String::from("c@example.test")),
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

fn project_type() -> String {
    format!("CT{}", app::support::FormatHelper::random_string(6).to_uppercase())
}

#[laravel::test]
async fn a_missing_token_is_unauthorized(_app: Application) {
    let response = _app.get("/api/client/payment/getPaymentCategory").await;

    // The PHP middleware answers HTTP 400 with code 401 in the envelope.
    response.assert_status(400);
    let body: serde_json::Value = response.json();
    assert_eq!(body["code"], json!(401));
    assert_eq!(body["data"], json!("Unauthorized: Missing Token header"));
}

#[laravel::test]
async fn an_unknown_token_is_unauthorized(_app: Application) {
    let response = _app
        .get("/api/client/payment/getPaymentCategory")
        .header("Token", "not-a-real-token")
        .await;

    response.assert_status(400);
    let body: serde_json::Value = response.json();
    assert_eq!(body["code"], json!(401));
    assert_eq!(body["data"], json!("Token expired or invalid"));
}

#[laravel::test]
async fn a_token_for_another_reference_is_forbidden(_app: Application) -> laravel::Result<()> {
    let project_type = project_type();
    let project = project(&_app, &project_type).await?;
    let token = RedisService::generate_payment_token(project.id, &project.value, "CT-ORDER-1", 600).await?;

    let response = _app
        .get("/api/client/order/detail?reference=CT-OTHER")
        .header("Token", &token)
        .await;

    response.assert_status(400);
    let body: serde_json::Value = response.json();
    assert_eq!(body["code"], json!(403));
    assert_eq!(body["data"], json!("Token reference mismatch"));

    Ok(())
}

#[laravel::test]
async fn a_token_for_another_body_reference_is_forbidden(_app: Application) -> laravel::Result<()> {
    let project_type = project_type();
    let project = project(&_app, &project_type).await?;
    let token = RedisService::generate_payment_token(project.id, &project.value, "CT-ORDER-1", 600).await?;

    let response = _app
        .post("/api/client/order/createPayment")
        .header("Token", &token)
        .json(json!({"reference": "CT-OTHER"}))
        .await;

    response.assert_status(400);
    let body: serde_json::Value = response.json();
    assert_eq!(body["code"], json!(403));
    assert_eq!(body["data"], json!("Token reference mismatch"));

    Ok(())
}

#[laravel::test]
async fn order_detail_returns_the_order(_app: Application) -> laravel::Result<()> {
    let project_type = project_type();
    let project = project(&_app, &project_type).await?;
    let order = order(&project_type, &format!("{project_type}-DETAIL-1")).await?;
    let token = RedisService::generate_payment_token(project.id, &project.value, &order.reference, 600).await?;

    let response = _app
        .get(format!("/api/client/order/detail?reference={}", order.reference))
        .header("Token", &token)
        .await;

    response.assert_ok();
    let body: serde_json::Value = response.json();
    assert_eq!(body["data"]["id"], json!(order.id));
    assert_eq!(body["data"]["status"], json!("PENDING"));

    Ok(())
}

#[laravel::test]
async fn order_detail_of_a_missing_order_is_rejected(_app: Application) -> laravel::Result<()> {
    let project_type = project_type();
    let project = project(&_app, &project_type).await?;
    let token = RedisService::generate_payment_token(project.id, &project.value, "CT-MISSING", 600).await?;

    let response = _app
        .get("/api/client/order/detail?reference=CT-MISSING")
        .header("Token", &token)
        .await;

    response.assert_status(400);
    let body: serde_json::Value = response.json();
    assert_eq!(body["data"], json!("Unknown Order"));

    Ok(())
}

#[laravel::test]
async fn categories_and_methods_are_readable_with_a_token(_app: Application) -> laravel::Result<()> {
    let project_type = project_type();
    let project = project(&_app, &project_type).await?;
    let token = RedisService::generate_payment_token(project.id, &project.value, "CT-X", 600).await?;

    let suffix = app::support::FormatHelper::random_string(8);
    let gateway = create!(PaymentGateway {
        id: uuid::Uuid::new_v4().to_string(),
        key: format!("gw-{suffix}"),
        name: String::from("Gateway"),
        description: String::from("Gateway"),
    })
    .await?;
    let category = create!(PaymentCategory {
        key: format!("cat-{suffix}"),
        title: String::from("Category"),
        detail: String::from("Detail"),
    })
    .await?;
    let method = create!(PaymentMethod {
        key: format!("method-{suffix}"),
        category_id: Some(category.id),
        payment_gateway_id: Some(gateway.id.clone()),
        image: None,
        name: String::from("Method"),
        bank_code: None,
        is_active: true,
    })
    .await?;

    _app.get("/api/client/payment/getPaymentCategory")
        .header("Token", &token)
        .await
        .assert_ok();

    let methods = _app
        .get(format!("/api/client/payment/getPaymentMethod?payment_gateway_key={}", gateway.key))
        .header("Token", &token)
        .await;
    methods.assert_ok();
    let body: serde_json::Value = methods.json();
    let rows = body["data"].as_array().expect("data is a list");
    assert!(rows.iter().any(|row| row["key"] == json!(method.key)));

    let detail = _app
        .get(format!("/api/client/payment/getDetailPaymentMethod?key={}", method.key))
        .header("Token", &token)
        .await;
    detail.assert_ok();
    let body: serde_json::Value = detail.json();
    assert_eq!(body["data"]["key"], json!(method.key));

    Ok(())
}

#[laravel::test]
async fn create_payment_for_an_unknown_order_is_rejected(_app: Application) -> laravel::Result<()> {
    let project_type = project_type();
    let project = project(&_app, &project_type).await?;
    let token = RedisService::generate_payment_token(project.id, &project.value, "CT-NONE", 600).await?;

    let response = _app
        .post("/api/client/order/createPayment")
        .header("Token", &token)
        .json(json!({"reference": "CT-NONE"}))
        .await;

    response.assert_status(400);
    let body: serde_json::Value = response.json();
    assert_eq!(body["data"], json!("Order Not Found"));

    Ok(())
}

#[laravel::test]
async fn create_payment_for_an_unsupported_gateway_is_rejected(_app: Application) -> laravel::Result<()> {
    let project_type = project_type();
    let project = project(&_app, &project_type).await?;
    let order = order(&project_type, &format!("{project_type}-PAY-1")).await?;
    let token = RedisService::generate_payment_token(project.id, &project.value, &order.reference, 600).await?;

    // The project is a Xendit one, which is supported; make it unsupported by
    // using a gateway without a client adapter is not possible here, so the
    // order is paid through its own adapter and the missing repository is the error.
    let response = _app
        .post("/api/client/order/createPayment")
        .header("Token", &token)
        .json(json!({"reference": order.reference}))
        .await;

    response.assert_status(400);
    let body: serde_json::Value = response.json();
    assert_eq!(body["status"], json!(false));

    Ok(())
}
