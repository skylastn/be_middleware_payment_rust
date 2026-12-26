//! Midtrans adapter (`MidtransService`).
//!
//! Creates a Snap transaction and stores the order afterwards, as the PHP
//! service does: the gateway response decides the order's URL and stored
//! value (QR string, VA number, bill key).

use crate::enums::OrderStatus;
use crate::models::{Order, Project};
use crate::models::request::payment::OrderRequest;
use crate::models::response::gateway::OrderCreationResult;
use crate::exceptions::GatewayError;
use crate::services::{OrderService, PaymentRepositoryService};
use crate::support::OrderIdGenerator;

/// Create an order and its Midtrans Snap transaction.
pub async fn create_order(
    project: &Project,
    request: &OrderRequest,
) -> Result<(Order, OrderCreationResult), GatewayError> {
    let repository = PaymentRepositoryService::resolve(
        "midtrans",
        Some(request.mode),
        request.payment_repository_id.as_deref(),
    )
    .await?
    .ok_or_else(|| GatewayError::new("Payment Repository Not Found"))?;

    let order_id = OrderIdGenerator::generate().await?;
    let reference = request.reference(project);

    let params = serde_json::json!({
        "transaction_details": {
            "order_id": reference,
            "gross_amount": request.amount,
        },
        "credit_card": {"secure": true},
        "customer_details": {
            "first_name": request.first_name.clone().unwrap_or_default(),
            "last_name": request.last_name.clone().unwrap_or_default(),
            "email": request.email.clone().unwrap_or_else(|| String::from("xfit.id@gmail.com")),
            "phone": request.phone.clone().unwrap_or_else(|| String::from("081512356123")),
        },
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
        return_url: request.return_url.clone().or_else(|| Some(project.callback.clone())),
        notes: None,
        gateway_reference: None,
        gateway_bill_number: None,
    })
    .await?;

    crate::support::LogHelper::send_log(
        "Request Order Midtrans",
        &params,
        Some(project.id),
        "request_order_midtrans",
        "SYSTEM",
    )
    .await;

    let response = create_transaction(&repository, &params).await?;

    crate::support::LogHelper::send_log(
        "Response Order Midtrans",
        &response,
        Some(project.id),
        "response_order_midtrans",
        "SYSTEM",
    )
    .await;

    let redirect_url = response
        .get("redirect_url")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned);

    // The first value the response carries decides what the client shows.
    let global_value = response
        .get("qr_string")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned)
        .or_else(|| {
            response
                .pointer("/va_numbers/0/va_number")
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned)
        })
        .or_else(|| {
            ["permata_va_number", "bca_va_number", "bri_va_number", "bni_va_number", "bill_key"]
                .iter()
                .find_map(|key| response.get(key).and_then(serde_json::Value::as_str).map(str::to_owned))
        });

    let mut order = order;
    laravel::model::update!(order {
        response: Some(response.to_string()),
        payment_repository_id: Some(repository.id.clone()),
        url: redirect_url.clone(),
        value: global_value,
    })
    .await?;

    OrderService::log_history(
        &order,
        OrderStatus::Pending,
        "ORDER_CREATE_MIDTRANS",
        Some("Order created with status PENDING"),
        Some(&params),
        None,
    )
    .await?;

    Ok((
        order,
        OrderCreationResult {
            message: String::from("Success Create Order Midtrans"),
            link: redirect_url,
            data: response,
        },
    ))
}

/// `POST {midtrans_url}` with basic authentication, as `createTransactionMidtrans`.
async fn create_transaction(
    repository: &crate::models::PaymentRepository,
    body: &serde_json::Value,
) -> Result<serde_json::Value, GatewayError> {
    use base64::Engine as _;

    let url = repository.credential_str("midtrans_url").unwrap_or_default().to_owned();
    let server_key = repository.credential_str("midtrans_serverkey").unwrap_or_default().to_owned();

    if url.is_empty() || server_key.is_empty() {
        return Err(GatewayError::new("Midtrans repository configuration is incomplete"));
    }

    let authorization = format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(format!("{server_key}:"))
    );

    let response = laravel::http::client::post(&url)
        .header("Authorization", authorization)
        .header("Content-Type", "application/json")
        .header("Accept", "application/json")
        .json(body)
        .send()
        .await
        .map_err(|error| GatewayError::new(format!("Midtrans request failed: {error}")))?;

    let status = response.status();
    let text = response.text().to_string();
    let decoded: serde_json::Value =
        serde_json::from_str(&text).unwrap_or_else(|_| serde_json::json!({"error_messages": ["Invalid JSON response from Midtrans"]}));

    if !response.successful() {
        let message = decoded
            .pointer("/error_messages/0")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("Midtrans rejected the transaction")
            .to_owned();

        return Err(GatewayError::with_code(message, status.as_u16()));
    }

    Ok(decoded)
}
