//! Xendit adapter (`XenditService`).
//!
//! Creates a Xendit invoice and stores the order before calling the gateway,
//! so a failed call still leaves a traceable order, exactly as the PHP
//! service does.

use crate::enums::OrderStatus;
use crate::models::{Order, Project};
use crate::models::request::payment::OrderRequest;
use crate::models::response::gateway::OrderCreationResult;
use crate::exceptions::GatewayError;
use crate::services::{OrderService, PaymentRepositoryService, RedisService};
use crate::support::OrderIdGenerator;

/// Create an order and its Xendit invoice.
pub async fn create_order(
    project: &Project,
    request: &OrderRequest,
) -> Result<(Order, OrderCreationResult), GatewayError> {
    let repository = PaymentRepositoryService::resolve(
        "xendit",
        Some(request.mode),
        request.payment_repository_id.as_deref(),
    )
    .await?
    .ok_or_else(|| GatewayError::new("Payment Repository Not Found"))?;

    let secret_key = repository.credential_str("xendit_secretkey").unwrap_or_default().to_owned();
    if secret_key.is_empty() {
        return Err(GatewayError::new("Xendit Secret Key Not Configured"));
    }

    let return_url = request.return_url.clone().unwrap_or_default();
    let reference = request.reference(project);
    let order_id = OrderIdGenerator::generate().await?;
    let invoice_duration = (request.expiry_period.unwrap_or(0) * 60).max(0) as u64;

    let params = serde_json::json!({
        "external_id": reference,
        "amount": request.amount,
        "description": request.product_details.clone().unwrap_or_else(|| "Payment".into()),
        "invoice_duration": invoice_duration,
        "success_redirect_url": return_url,
        "failure_redirect_url": project.callback,
        "currency": "IDR",
        "reminder_time": 1,
    });

    let order = laravel::model::create!(Order {
        id: order_id,
        payment_repository_id: None,
        r#type: project.r#type.clone(),
        reference: reference.clone(),
        name: request.customer_name(),
        payment_method: Some(String::new()),
        amount: request.amount_decimal(),
        expired_at: None,
        value: None,
        address: None,
        phone: None,
        status: Some(OrderStatus::Pending),
        mode: request.mode,
        email: request.email.clone(),
        request: Some(params.to_string()),
        response: None,
        callback: None,
        url: None,
        // Stored as the PHP service stores it: the request's URL, else the callback.
        return_url: Some(if return_url.is_empty() { project.callback.clone() } else { return_url }),
        notes: None,
        gateway_reference: None,
        gateway_bill_number: None,
    })
    .await?;

    crate::support::LogHelper::send_log(
        "Request Order Xendit",
        &params,
        Some(project.id),
        "request_order_xendit",
        "SYSTEM",
    )
    .await;

    let invoice = create_invoice(&secret_key, &params).await?;

    crate::support::LogHelper::send_log(
        "Response Order Xendit",
        &invoice,
        Some(project.id),
        "response_order_xendit",
        "SYSTEM",
    )
    .await;

    let invoice_url = invoice.get("invoice_url").and_then(serde_json::Value::as_str).map(str::to_owned);
    let global_value = invoice
        .get("account_number")
        .or_else(|| invoice.get("qr_string"))
        .map(|value| match value {
            serde_json::Value::String(text) => text.clone(),
            other => other.to_string(),
        });

    let mut order = order;
    laravel::model::update!(order {
        response: Some(invoice.to_string()),
        url: invoice_url.clone(),
        value: global_value,
        payment_repository_id: Some(repository.id.clone()),
    })
    .await?;

    OrderService::log_history(
        &order,
        OrderStatus::Pending,
        "ORDER_CREATE_XENDIT",
        Some("Order created with status PENDING"),
        Some(&params),
        None,
    )
    .await?;

    // The checkout token lets the client page read this order.
    let _ = RedisService::generate_payment_token(project.id, &project.value, &reference, 7200).await;

    Ok((
        order,
        OrderCreationResult {
            message: String::from("Success Create Order"),
            link: invoice_url,
            data: invoice,
        },
    ))
}

/// `POST https://api.xendit.co/v2/invoices` with basic authentication.
async fn create_invoice(secret_key: &str, params: &serde_json::Value) -> Result<serde_json::Value, GatewayError> {
    use base64::Engine as _;

    let authorization = format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(format!("{secret_key}:"))
    );

    let response = laravel::http::client::post("https://api.xendit.co/v2/invoices")
        .header("Authorization", authorization)
        .header("Accept", "application/json")
        .json(params)
        .send()
        .await
        .map_err(|error| GatewayError::new(format!("Xendit request failed: {error}")))?;

    let decoded: serde_json::Value = serde_json::from_str(&response.text())
        .map_err(|_| GatewayError::new("Xendit returned an invalid response"))?;

    if !response.successful() {
        let message = decoded
            .get("message")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("Xendit rejected the invoice");

        return Err(GatewayError::new(format!("Xendit error: {message}")));
    }

    Ok(decoded)
}
