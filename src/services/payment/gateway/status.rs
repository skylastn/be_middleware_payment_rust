//! Status inquiry adapters (`checkStatus` of each gateway service).
//!
//! Each adapter asks the gateway for an order's live status and returns the
//! raw payload. [`crate::support::order_status_resource`] normalizes it for
//! the API.

use crate::enums::ProjectSlug;
use crate::models::Order;
use crate::services::{GatewayError, PaymentRepositoryService};

/// Ask the gateway of an order for its live status.
pub async fn check_status(slug: ProjectSlug, order: &Order) -> Result<serde_json::Value, GatewayError> {
    match slug {
        ProjectSlug::Xendit => xendit(order).await,
        ProjectSlug::Midtrans => midtrans(order).await,
        ProjectSlug::Duitku => duitku(order).await,
        ProjectSlug::Stripe => stripe(order).await,
        ProjectSlug::BankAgi => super::bank_agi::check_status(order, false).await,
        other => Err(GatewayError::new(format!(
            "Status check is not supported for gateway: {}",
            other.as_str()
        ))),
    }
}

/// `StripeService::checkStatus`: retrieve either a Checkout Session (with
/// `payment_intent` expanded) or a PaymentIntent.
async fn stripe(order: &Order) -> Result<serde_json::Value, GatewayError> {
    let repository = PaymentRepositoryService::resolve(
        "stripe",
        Some(order.mode),
        order.payment_repository_id.as_deref(),
    )
    .await?
    .ok_or_else(|| GatewayError::new("Payment Repository Not Found"))?;

    let secret_key = repository
        .credential_str("stripe_secretkey")
        .unwrap_or_default()
        .to_owned();
    if secret_key.is_empty() {
        return Err(GatewayError::new("Stripe Secret Key Not Configured"));
    }

    let response_data: serde_json::Value = order
        .response
        .as_deref()
        .and_then(|raw| serde_json::from_str(raw).ok())
        .unwrap_or(serde_json::Value::Null);

    let object_type = response_data.get("object").and_then(serde_json::Value::as_str);
    let object_id = response_data.get("id").and_then(serde_json::Value::as_str);

    let url = match (object_type, object_id) {
        (Some("checkout.session"), Some(id)) => {
            format!("https://api.stripe.com/v1/checkout/sessions/{id}?expand[]=payment_intent")
        }
        (Some("payment_intent"), Some(id)) => {
            format!("https://api.stripe.com/v1/payment_intents/{id}")
        }
        _ => {
            return Err(GatewayError::new(
                "Unable to determine Stripe object (checkout.session or payment_intent) for status check on this order",
            ));
        }
    };

    let response = laravel::http::client::get(&url)
        .header("Authorization", format!("Bearer {secret_key}"))
        .header("Accept", "application/json")
        .send()
        .await
        .map_err(|error| GatewayError::new(format!("Stripe request failed: {error}")))?;

    let decoded: serde_json::Value = serde_json::from_str(&response.text())
        .map_err(|_| GatewayError::new("Stripe status inquiry returned an invalid response"))?;

    if !response.successful() {
        let message = decoded
            .pointer("/error/message")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("Stripe status inquiry failed");

        return Err(GatewayError::new(format!("Stripe error: {message}")));
    }

    Ok(decoded)
}

/// `XenditService::checkStatus`: by invoice id when stored, else by external id.
async fn xendit(order: &Order) -> Result<serde_json::Value, GatewayError> {
    let repository = PaymentRepositoryService::resolve(
        "xendit",
        Some(order.mode),
        order.payment_repository_id.as_deref(),
    )
    .await?
    .ok_or_else(|| GatewayError::new("Xendit payment repository not found"))?;

    let secret_key = repository.credential_str("xendit_secretkey").unwrap_or_default().to_owned();
    if secret_key.is_empty() {
        return Err(GatewayError::new("Missing xendit_secretkey in repository configuration"));
    }

    use base64::Engine as _;
    let authorization = format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(format!("{secret_key}:"))
    );

    let stored: serde_json::Value = order
        .response
        .as_deref()
        .and_then(|raw| serde_json::from_str(raw).ok())
        .unwrap_or(serde_json::Value::Null);

    let invoice_id = stored
        .get("id")
        .or_else(|| stored.pointer("/data/id"))
        .and_then(serde_json::Value::as_str);

    let url = match invoice_id {
        Some(id) => format!("https://api.xendit.co/v2/invoices/{id}"),
        None => format!(
            "https://api.xendit.co/v2/invoices?external_id={}",
            url_encode(&order.reference)
        ),
    };

    let response = laravel::http::client::get(&url)
        .header("Authorization", authorization)
        .header("Accept", "application/json")
        .send()
        .await
        .map_err(|error| GatewayError::new(format!("Xendit request failed: {error}")))?;

    let decoded: serde_json::Value = serde_json::from_str(&response.text())
        .map_err(|_| GatewayError::new("Xendit status inquiry returned an invalid response"))?;

    if let Some(error_code) = decoded.get("error_code") {
        let message = decoded
            .get("message")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_else(|| error_code.as_str().unwrap_or("unknown error"));

        return Err(GatewayError::new(format!("Xendit status inquiry failed: {message}")));
    }

    // The list endpoint answers an array: the first invoice is the order's.
    if let Some(first) = decoded.as_array().and_then(|items| items.first()) {
        return Ok(first.clone());
    }

    Ok(decoded)
}

/// `MidtransService::checkStatus`: `GET /v2/{reference}/status`.
async fn midtrans(order: &Order) -> Result<serde_json::Value, GatewayError> {
    let repository = PaymentRepositoryService::resolve(
        "midtrans",
        Some(order.mode),
        order.payment_repository_id.as_deref(),
    )
    .await?
    .ok_or_else(|| GatewayError::new("Midtrans payment repository not found"))?;

    let server_key = repository.credential_str("midtrans_serverkey").unwrap_or_default().to_owned();
    if server_key.is_empty() {
        return Err(GatewayError::new("Missing midtrans_serverkey in repository configuration"));
    }

    let is_sandbox = order.mode == crate::enums::PaymentModeType::Sandbox || server_key.starts_with("SB-");
    let base_url = if is_sandbox {
        "https://api.sandbox.midtrans.com"
    } else {
        "https://api.midtrans.com"
    };

    use base64::Engine as _;
    let authorization = format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(format!("{server_key}:"))
    );

    let response = laravel::http::client::get(format!("{base_url}/v2/{}/status", order.reference))
        .header("Authorization", authorization)
        .header("Accept", "application/json")
        .send()
        .await
        .map_err(|error| GatewayError::new(format!("Midtrans request failed: {error}")))?;

    let decoded: serde_json::Value = serde_json::from_str(&response.text())
        .map_err(|_| GatewayError::new("Midtrans status inquiry returned an invalid response"))?;

    let status_code = decoded
        .get("status_code")
        .and_then(|value| value.as_str().and_then(|text| text.parse::<i64>().ok()).or_else(|| value.as_i64()))
        .unwrap_or(0);
    let has_transaction_status = decoded.get("transaction_status").is_some_and(|value| !value.is_null());

    if status_code >= 400 && !has_transaction_status {
        let message = decoded
            .get("status_message")
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned)
            .unwrap_or_else(|| format!("HTTP {status_code}"));

        return Err(GatewayError::new(format!("Midtrans status inquiry failed: {message}")));
    }

    Ok(decoded)
}

/// `DuitkuService::checkStatus`: `POST /api/merchant/transactionStatus`.
async fn duitku(order: &Order) -> Result<serde_json::Value, GatewayError> {
    let repository = PaymentRepositoryService::resolve(
        "duitku",
        Some(order.mode),
        order.payment_repository_id.as_deref(),
    )
    .await?
    .ok_or_else(|| GatewayError::new("Duitku payment repository not found"))?;

    let api_key = repository.credential_str("duitku_mk").unwrap_or_default().to_owned();
    let merchant_code = repository.credential_str("duitku_mc").unwrap_or_default().to_owned();
    if api_key.is_empty() || merchant_code.is_empty() {
        return Err(GatewayError::new("Duitku repository configuration is incomplete"));
    }

    use md5::Digest as _;
    let payload = serde_json::json!({
        "merchantCode": merchant_code,
        "merchantOrderId": order.reference,
        "signature": hex::encode(md5::Md5::digest(
            format!("{merchant_code}{}{api_key}", order.reference).as_bytes()
        )),
    });

    let base_url = if order.mode.is_production() {
        "https://api-prod.duitku.com"
    } else {
        "https://api-sandbox.duitku.com"
    };

    let response = laravel::http::client::post(format!("{base_url}/api/merchant/transactionStatus"))
        .header("Content-Type", "application/json")
        .json(&payload)
        .send()
        .await
        .map_err(|error| GatewayError::new(format!("Duitku request failed: {error}")))?;

    let body = response.text().to_string();
    serde_json::from_str(&body).map_err(|_| GatewayError::new("Duitku status inquiry returned an invalid response"))
}

/// Percent-encode a query value, as PHP's `http_build_query` does for these ids.
fn url_encode(value: &str) -> String {
    url::form_urlencoded::byte_serialize(value.as_bytes()).collect()
}
