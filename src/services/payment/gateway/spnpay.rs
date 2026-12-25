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

/// Submit an existing SPNPay order to the chosen payment method
/// (`SPNPayService::createOrderPaymentSPNPay`).
pub async fn create_order_payment(
    project: &Project,
    payload: &serde_json::Value,
    existing_order: &Order,
) -> Result<(Order, OrderCreationResult), GatewayError> {
    let repo_id = payload
        .get("paymentGatewayId")
        .or_else(|| payload.get("paymentRepositoryId"))
        .and_then(serde_json::Value::as_str);

    let repository = crate::services::PaymentRepositoryService::resolve(
        "spnpay",
        Some(existing_order.mode),
        repo_id,
    )
    .await?
    .ok_or_else(|| GatewayError::new("Payment Repository Not Found"))?;

    let method_key = payload
        .get("paymentMethod")
        .or_else(|| payload.get("payment_method"))
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_owned();

    let method = crate::models::PaymentMethod::query()
        .filter(crate::models::PaymentMethod::key.eq(method_key.as_str()))
        .first()
        .await
        .map_err(|error| GatewayError::new(error.to_string()))?;
    let Some(method) = method else {
        return Err(GatewayError::new("Sorry Payment Method Unavailable"));
    };

    let gateway_matches = match method.payment_gateway_id.as_deref() {
        Some(gateway_id) => crate::models::PaymentGateway::find(gateway_id.to_owned())
            .await
            .ok()
            .flatten()
            .is_some_and(|gw| gw.key == "spnpay"),
        None => false,
    };
    if !gateway_matches {
        return Err(GatewayError::new("Sorry Payment Method Unavailable"));
    }

    let base_url = repository.credential_str("url_spnpay").unwrap_or_default();
    let secret = repository.credential_str("spnpay_secretkey").unwrap_or_default();
    let token = repository.credential_str("spnpay_token").unwrap_or_default();
    let url = format!("{base_url}/{}", method.key);

    let request_order: serde_json::Value = existing_order
        .request
        .as_deref()
        .and_then(|raw| serde_json::from_str(raw).ok())
        .unwrap_or_else(|| serde_json::json!({}));

    let params = serde_json::json!({
        "bankCode": method.bank_code,
        "singleUse": request_order.get("singleUse").cloned().unwrap_or(serde_json::json!(true)),
        "type": request_order.get("type").cloned().unwrap_or(serde_json::json!("ClosedAmount")),
        "reference": request_order.get("reference").cloned().unwrap_or(serde_json::json!(existing_order.reference)),
        "amount": request_order.get("amount").cloned().unwrap_or(serde_json::json!(existing_order.amount.to_f64().unwrap_or(0.0))),
        "expiryMinutes": request_order.get("expiryMinutes").cloned().unwrap_or(serde_json::json!(60)),
        "viewName": request_order.get("viewName").cloned().unwrap_or(serde_json::json!("AndalanSoftware")),
        "additionalInfo": {
            "callback": format!(
                "{}/api/payment/callbackSPNPay",
                laravel::config().app.url.trim_end_matches('/')
            ),
        },
    });

    let signature = {
        use hmac::{Hmac, Mac};
        use sha2::Sha512;
        let mut mac = <Hmac<Sha512> as hmac::digest::KeyInit>::new_from_slice(token.as_bytes())
            .map_err(|_| GatewayError::new("Invalid SPNPay token"))?;
        mac.update(format!("{secret}{params}").as_bytes());
        hex::encode(mac.finalize().into_bytes())
    };

    crate::support::LogHelper::send_log(
        "Request Order SPNPay",
        &serde_json::json!({"url": url, "request": params}),
        Some(project.id),
        "request_order_spnpay",
        "SYSTEM",
    )
    .await;

    let response = laravel::http::client::post(&url)
        .header("On-Key", secret)
        .header("On-Token", token)
        .header("On-Signature", signature)
        .header("Accept", "application/json")
        .header("Content-Type", "application/json")
        .json(&params)
        .send()
        .await;

    let decoded: serde_json::Value = match response {
        Ok(res) => serde_json::from_str(&res.text()).unwrap_or(serde_json::Value::Null),
        Err(error) => serde_json::json!({"error": error.to_string()}),
    };

    crate::support::LogHelper::send_log(
        "Response Order SPNPay",
        &decoded,
        Some(project.id),
        "response_order_spnpay",
        "SYSTEM",
    )
    .await;

    let res_data = decoded.get("responseData");
    let global_value = res_data
        .and_then(|d| {
            d.pointer("/virtualAccount/vaNumber")
                .or_else(|| d.pointer("/qris/content"))
                .or_else(|| d.pointer("/retail/paymentCode"))
        })
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned);

    let mut order = existing_order.clone();
    laravel::model::update!(order {
        request: Some(params.to_string()),
        payment_method: Some(method_key),
        payment_repository_id: Some(repository.id.clone()),
        response: res_data.map(|d| d.to_string()),
        value: global_value.clone(),
    })
    .await?;

    Ok((
        order,
        OrderCreationResult {
            message: String::from("Success Create Order Payment SPNPay"),
            link: None,
            data: res_data.cloned().unwrap_or(serde_json::Value::Null),
        },
    ))
}
