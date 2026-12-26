//! Duitku adapter (`DuitkuService`).
//!
//! Two flows, as the PHP service: an explicit payment method uses the v2
//! inquiry API, without one it uses the hosted payment page (POP). The order
//! is stored *after* the gateway answers, so its URL and VA/QR value come
//! straight from the response.

use crate::enums::OrderStatus;
use crate::models::{Order, Project};
use crate::models::request::payment::OrderRequest;
use crate::models::response::gateway::OrderCreationResult;
use crate::exceptions::GatewayError;
use crate::services::{OrderService, PaymentRepositoryService};
use crate::support::OrderIdGenerator;

/// Duitku endpoints for one mode.
struct DuitkuConfig {
    api_key: String,
    merchant_code: String,
    sandbox: bool,
}

impl DuitkuConfig {
    fn api_base_url(&self) -> &'static str {
        if self.sandbox {
            "https://sandbox.duitku.com"
        } else {
            "https://passport.duitku.com"
        }
    }

    fn pop_base_url(&self) -> &'static str {
        if self.sandbox {
            "https://api-sandbox.duitku.com"
        } else {
            "https://api-prod.duitku.com"
        }
    }
}

/// Serialize whole-number IDR amounts as JSON integers for Duitku v2
/// (`paymentAmount` and `itemDetails[0].price` reject floats like `10000.0`).
pub fn duitku_amount_value(amount: f64) -> serde_json::Value {
    if amount.is_finite()
        && amount.fract() == 0.0
        && amount >= i64::MIN as f64
        && amount <= i64::MAX as f64
    {
        serde_json::json!(amount as i64)
    } else {
        serde_json::json!(amount)
    }
}

/// Create an order and its Duitku invoice.
pub async fn create_order(
    project: &Project,
    request: &OrderRequest,
) -> Result<(Order, OrderCreationResult), GatewayError> {
    let repository = PaymentRepositoryService::resolve(
        "duitku",
        Some(request.mode),
        request.payment_repository_id.as_deref(),
    )
    .await?
    .ok_or_else(|| GatewayError::new("Payment Repository Not Found"))?;

    let config = DuitkuConfig {
        api_key: repository.credential_str("duitku_mk").unwrap_or_default().to_owned(),
        merchant_code: repository.credential_str("duitku_mc").unwrap_or_default().to_owned(),
        sandbox: !request.mode.is_production(),
    };

    if config.api_key.is_empty() || config.merchant_code.is_empty() {
        return Err(GatewayError::new("Duitku repository configuration is incomplete"));
    }

    let order_id = OrderIdGenerator::generate().await?;
    let reference = request.reference(project);
    let app_url = laravel::config().app.url.clone();
    let default_url = format!("{}/api/callback/duitku", app_url.trim_end_matches('/'));

    let email = request
        .email
        .clone()
        .unwrap_or_else(|| String::from("admin@ngudek.com"));
    let phone = request
        .phone
        .clone()
        .unwrap_or_else(|| String::from("081512356123"));
    let product_details = request
        .product_details
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .unwrap_or("Payment")
        .to_owned();
    let item_name: String = product_details.chars().take(50).collect();
    let return_url = request.return_url.clone().unwrap_or_else(|| default_url.clone());
    let expiry_period = request.expiry_period.unwrap_or(60);

    let address = serde_json::json!({
        "firstName": request.first_name.clone().unwrap_or_default(),
        "lastName": request.last_name.clone().unwrap_or_default(),
        "address": request.address.clone().unwrap_or_default(),
        "city": "Jakarta",
        "postalCode": "11530",
        "phone": phone,
        "countryCode": "ID",
    });

    let amount_value = duitku_amount_value(request.amount);
    let amount_text = amount_value.to_string();

    use md5::Digest as _;

    let signature = hex::encode(
        md5::Md5::digest(
            format!("{}{}{}{}", config.merchant_code, reference, amount_text, config.api_key).as_bytes(),
        ),
    );

    let mut params = serde_json::json!({
        "merchantCode": config.merchant_code,
        "signature": signature,
        "paymentAmount": amount_value,
        "merchantOrderId": reference,
        "productDetails": product_details,
        "additionalParam": "",
        "merchantUserInfo": "",
        "customerVaName": request.first_name.clone().unwrap_or_default(),
        "email": email,
        "phoneNumber": phone,
        "itemDetails": [{
            "name": item_name,
            "price": amount_value,
            "quantity": 1,
        }],
        "customerDetail": {
            "firstName": request.first_name.clone().unwrap_or_default(),
            "lastName": request.last_name.clone().unwrap_or_default(),
            "email": email,
            "phoneNumber": phone,
            "billingAddress": address,
            "shippingAddress": address,
        },
        "callbackUrl": default_url,
        "returnUrl": return_url,
        "expiryPeriod": expiry_period,
    });

    let payment_method = request.payment_method.clone().filter(|method| !method.is_empty());
    if let Some(payment_method) = &payment_method {
        params["paymentMethod"] = serde_json::json!(payment_method);
    }

    crate::support::LogHelper::send_log(
        "Request Order Duitku",
        &params,
        Some(project.id),
        "request_order_duitku",
        "SYSTEM",
    )
    .await;

    let response = if payment_method.is_some() {
        create_invoice(&config, &params).await?
    } else {
        create_pop_invoice(&config, &params).await?
    };

    crate::support::LogHelper::send_log(
        "Response Order Duitku",
        &response,
        Some(project.id),
        "response_order_duitku",
        "SYSTEM",
    )
    .await;

    let global_value = response
        .get("vaNumber")
        .or_else(|| response.get("qrString"))
        .map(|value| match value {
            serde_json::Value::String(text) => text.clone(),
            other => other.to_string(),
        });
    let payment_url = response
        .get("paymentUrl")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned);

    let order = laravel::model::create!(Order {
        id: order_id,
        payment_repository_id: Some(repository.id.clone()),
        r#type: project.r#type.clone(),
        reference: reference.clone(),
        name: request.customer_name(),
        payment_method: payment_method.clone().unwrap_or_default(),
        amount: request.amount_decimal(),
        expired_at: {
            let at: laravel::time::Timestamp =
                (laravel::now() + jiff::Span::new().minutes(expiry_period)).into();
            Some(at)
        },
        value: global_value.clone(),
        address: None,
        phone: None,
        status: Some(OrderStatus::Pending),
        mode: request.mode,
        email: Some(email),
        request: Some(params.to_string()),
        response: Some(response.to_string()),
        callback: None,
        url: payment_url.clone(),
        return_url: Some(return_url),
        notes: None,
        gateway_reference: None,
        gateway_bill_number: None,
    })
    .await?;

    OrderService::log_history(
        &order,
        OrderStatus::Pending,
        "ORDER_CREATE_DUITKU",
        Some("Order created with status PENDING"),
        Some(&params),
        None,
    )
    .await?;

    Ok((
        order,
        OrderCreationResult {
            message: String::from("Success Create Order Duitku"),
            link: payment_url,
            data: response,
        },
    ))
}

/// Attach a payment method to an existing Duitku order (`DuitkuService::createOrderPaymentDuitku`).
pub async fn create_order_payment(
    project: &Project,
    payload: &serde_json::Value,
    existing_order: &Order,
) -> Result<(Order, OrderCreationResult), GatewayError> {
    let repository = PaymentRepositoryService::resolve(
        "duitku",
        Some(existing_order.mode),
        existing_order.payment_repository_id.as_deref(),
    )
    .await?
    .ok_or_else(|| GatewayError::new("Payment Repository Not Found"))?;

    let config = DuitkuConfig {
        api_key: repository.credential_str("duitku_mk").unwrap_or_default().to_owned(),
        merchant_code: repository.credential_str("duitku_mc").unwrap_or_default().to_owned(),
        sandbox: !existing_order.mode.is_production(),
    };
    if config.api_key.is_empty() || config.merchant_code.is_empty() {
        return Err(GatewayError::new("Duitku repository configuration is incomplete"));
    }

    let mut params: serde_json::Value = existing_order
        .request
        .as_deref()
        .and_then(|raw| serde_json::from_str(raw).ok())
        .unwrap_or_else(|| serde_json::json!({}));

    let payment_method = payload
        .get("paymentMethod")
        .or_else(|| payload.get("payment_method"))
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_owned();
    params["paymentMethod"] = serde_json::json!(payment_method);

    let merchant_order_id = params
        .get("merchantOrderId")
        .and_then(serde_json::Value::as_str)
        .unwrap_or(existing_order.reference.as_str())
        .to_owned();
    let payment_amount = params
        .get("paymentAmount")
        .map(|value| match value {
            serde_json::Value::String(text) => text.clone(),
            other => other.to_string(),
        })
        .unwrap_or_else(|| existing_order.amount.to_string());

    use md5::Digest as _;
    let signature = hex::encode(md5::Md5::digest(
        format!("{}{}{}{}", config.merchant_code, merchant_order_id, payment_amount, config.api_key)
            .as_bytes(),
    ));
    params["signature"] = serde_json::json!(signature);

    crate::support::LogHelper::send_log(
        "Request Order Payment Duitku",
        &params,
        Some(project.id),
        "request_order_payment_duitku",
        "SYSTEM",
    )
    .await;

    let response = create_invoice(&config, &params).await?;

    crate::support::LogHelper::send_log(
        "Response Order Payment Duitku",
        &response,
        Some(project.id),
        "response_order_payment_duitku",
        "SYSTEM",
    )
    .await;

    let global_value = response
        .get("vaNumber")
        .or_else(|| response.get("qrString"))
        .map(|value| match value {
            serde_json::Value::String(text) => text.clone(),
            other => other.to_string(),
        });
    let payment_url = response
        .get("paymentUrl")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned);

    let mut order = existing_order.clone();
    laravel::model::update!(order {
        request: Some(params.to_string()),
        payment_method: Some(payment_method),
        response: Some(response.to_string()),
        url: payment_url.clone(),
        value: global_value.clone(),
        payment_repository_id: Some(repository.id.clone()),
    })
    .await?;

    Ok((
        order,
        OrderCreationResult {
            message: String::from("Success Create Order Payment Duitku"),
            link: payment_url,
            data: serde_json::json!({
                "result": response,
                "value": global_value,
            }),
        },
    ))
}

/// The v2 inquiry call, used when the request names a payment method.
async fn create_invoice(
    config: &DuitkuConfig,
    params: &serde_json::Value,
) -> Result<serde_json::Value, GatewayError> {
    let url = format!("{}/webapi/api/merchant/v2/inquiry", config.api_base_url());

    post_json(&url, &[], params).await
}

/// The hosted payment page call, used without a payment method.
async fn create_pop_invoice(
    config: &DuitkuConfig,
    params: &serde_json::Value,
) -> Result<serde_json::Value, GatewayError> {
    use sha2::Digest as _;

    let timestamp = chrono::Utc::now().timestamp_millis();
    let signature = hex::encode(sha2::Sha256::digest(
        format!("{}{}{}", config.merchant_code, timestamp, config.api_key).as_bytes(),
    ));

    let headers = vec![
        ("x-duitku-signature", signature),
        ("x-duitku-timestamp", timestamp.to_string()),
        ("x-duitku-merchantcode", config.merchant_code.clone()),
    ];
    let url = format!("{}/api/merchant/createInvoice", config.pop_base_url());

    post_json(&url, &headers, params).await
}

/// POST JSON and decode the answer, failing on a gateway error like the PHP
/// repository does.
async fn post_json(
    url: &str,
    headers: &[(&str, String)],
    payload: &serde_json::Value,
) -> Result<serde_json::Value, GatewayError> {
    let mut request = laravel::http::client::post(url).header("Content-Type", "application/json");
    for (name, value) in headers {
        request = request.header(name, value);
    }

    let response = request
        .json(payload)
        .send()
        .await
        .map_err(|error| GatewayError::new(format!("Duitku request failed: {error}")))?;

    let status = response.status();
    let body = response.text().to_string();
    let decoded: serde_json::Value = serde_json::from_str(&body)
        .unwrap_or_else(|_| serde_json::Value::String(body.clone()));

    if !status.is_success() {
        let message = decoded
            .get("Message")
            .or_else(|| decoded.get("message"))
            .or_else(|| decoded.get("responseMessage"))
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned)
            .unwrap_or(body);

        return Err(GatewayError::new(format!(
            "Duitku Error: {} response: {message}",
            status.as_u16()
        )));
    }

    if let Some(message) = decoded.get("Message").and_then(serde_json::Value::as_str) {
        return Err(GatewayError::new(message.to_owned()));
    }

    Ok(decoded)
}
