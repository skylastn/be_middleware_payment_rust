//! SPNPay adapter (`SPNPayService`).
//!
//! Creating an order is local: it mints a checkout token in Redis and points
//! the client at the hosted payment page. The gateway is only called when the
//! customer picks a payment method, which is the client flow.

use crate::enums::OrderStatus;
use crate::models::{Order, Project};
use crate::models::request::payment::OrderRequest;
use crate::models::response::gateway::OrderCreationResult;
use crate::exceptions::GatewayError;
use crate::services::{OrderService, RedisService};
use crate::support::OrderIdGenerator;

/// Create an order and its checkout link.
pub async fn create_order(
    project: &Project,
    request: &OrderRequest,
) -> Result<(Order, OrderCreationResult), GatewayError> {
    let order_id = OrderIdGenerator::generate().await?;
    let reference = request.reference(project);
    let mode = request.mode;

    let payment_url_base = laravel::config()
        .section::<crate::config::services::Services>()
        .payment_url
        .clone()
        .unwrap_or_default();

    let token = RedisService::generate_payment_token(project.id, &project.value, &reference, 7200).await?;

    let has_method = request.payment_method.as_deref().is_some_and(|method| !method.is_empty());
    let payment_url = if has_method {
        format!("{payment_url_base}/detailpayment?token={token}&reference={reference}")
    } else {
        format!("{payment_url_base}/home?token={token}&reference={reference}")
    };

    let expiry_minutes = request.expiry_period.unwrap_or(60);
    let user_name = match request.last_name.as_deref().filter(|last| !last.is_empty()) {
        Some(last_name) => format!("{} {last_name}", request.first_name.clone().unwrap_or_else(|| String::from("AndalanSoftware"))),
        None => request.first_name.clone().unwrap_or_else(|| String::from("AndalanSoftware")),
    };

    let params = serde_json::json!({
        "singleUse": true,
        "type": "ClosedAmount",
        "reference": reference,
        "amount": request.amount,
        "expiryMinutes": expiry_minutes,
        "viewName": user_name,
        "additionalInfo": {
            "callback": format!(
                "{}/api/payment/callbackSPNPay",
                laravel::config().app.url.trim_end_matches('/')
            ),
        },
    });

    let expired_at: laravel::time::Timestamp =
        (laravel::now() + jiff::Span::new().minutes(expiry_minutes)).into();

    let order = laravel::model::create!(Order {
        id: order_id,
        payment_repository_id: None,
        r#type: project.r#type.clone(),
        reference: reference.clone(),
        name: request.customer_name(),
        payment_method: request.payment_method.clone().unwrap_or_default(),
        amount: request.amount_decimal(),
        expired_at: Some(expired_at),
        value: None,
        address: request.address.clone(),
        phone: request.phone.clone(),
        status: Some(OrderStatus::Pending),
        mode: mode,
        email: request.email.clone(),
        request: Some(params.to_string()),
        response: None,
        callback: None,
        url: Some(payment_url.clone()),
        return_url: request.return_url.clone().or_else(|| Some(project.callback.clone())),
        notes: request.product_details.clone(),
        gateway_reference: None,
        gateway_bill_number: None,
    })
    .await?;

    OrderService::log_history(
        &order,
        OrderStatus::Pending,
        "ORDER_CREATE_SPNPAY",
        Some("Order created with status PENDING"),
        Some(&params),
        None,
    )
    .await?;

    Ok((
        order,
        OrderCreationResult {
            message: String::from("Success Create Order SPNPay"),
            link: Some(payment_url),
            data: params,
        },
    ))
}
