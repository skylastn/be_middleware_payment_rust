//! Payout endpoint (`PayoutController`).

use laravel::http::{Request, Response};
use laravel::prelude::*;

use crate::enums::{PaymentModeType, PayoutGateway};
use crate::models::Project;
use crate::models::request::payment::PayoutRequest;
use crate::exceptions::PayoutError;
use crate::support::{ApiResponse, LogHelper, UrlHelper};

/// `POST /api/payout/create`
pub async fn create(request: Request) -> Response {
    let Some(project) = request.extension::<Project>().cloned() else {
        return ApiResponse::unauthorized(serde_json::json!("Unauthorized"), "Unauthorized", 401)
            .into_response();
    };
    let ip = request.ip().to_string();

    let payload: serde_json::Value = request.json().unwrap_or(serde_json::Value::Null);

    let Some(amount) = payload.get("amount").and_then(|value| match value {
        serde_json::Value::Number(number) => number.as_f64(),
        serde_json::Value::String(text) => text.parse().ok(),
        _ => None,
    }) else {
        return failed(PayoutError::new("The amount field is required."));
    };
    if amount < 0.01 {
        return failed(PayoutError::new("The amount field must be at least 0.01."));
    }

    let Some(bank_details) = payload.get("bank_details").filter(|value| value.is_object()) else {
        return failed(PayoutError::new("The bank details field is required."));
    };
    if bank_details
        .get("bank_account")
        .and_then(serde_json::Value::as_str)
        .is_none_or(str::is_empty)
    {
        return failed(PayoutError::new("The bank details.bank account field is required."));
    }

    let gateway_value = payload
        .get("gateway")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("stripe");
    let Some(gateway) = PayoutGateway::from_name(gateway_value) else {
        return failed(PayoutError::new(format!("Unsupported payout gateway: {gateway_value}")));
    };

    let mode = payload
        .get("mode")
        .and_then(serde_json::Value::as_str)
        .and_then(|mode| PaymentModeType::from_name(Some(mode)))
        .unwrap_or(PaymentModeType::Sandbox);

    let callback_url = payload
        .get("callback_url")
        .and_then(serde_json::Value::as_str)
        .filter(|url| !url.is_empty())
        .map(str::to_owned);

    if let Some(url) = &callback_url
        && url.len() > 2048
    {
        return failed(PayoutError::new("The callback url must not be greater than 2048 characters."));
    }
    if let Some(url) = &callback_url
        && !UrlHelper::is_public_https_url(url)
    {
        return failed(PayoutError::new("The callback_url must be a public https URL."));
    }

    let payout_request = PayoutRequest {
        amount,
        currency: payload
            .get("currency")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("myr")
            .to_owned(),
        gateway,
        mode,
        bank_details: bank_details.clone(),
        caller_reference: payload
            .get("reference")
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned),
        callback_url,
    };

    match crate::services::payment::payout_service::create(&project, &payout_request).await {
        Ok(result) => ApiResponse::success(result, "Payout created successfully", 200).into_response(),
        Err(error) => {
            LogHelper::send_error_log(
                &error.message,
                &serde_json::json!({
                    "code": error.code,
                    "gateway": payout_request.gateway.as_str(),
                    "reference": payout_request.caller_reference,
                }),
                Some(project.id),
                "error_create_payout",
                &ip,
            )
            .await;
            failed(error)
        }
    }
}

/// The failure envelope: HTTP 400 with the error code inside.
fn failed(error: PayoutError) -> Response {
    ApiResponse::failed_simple(serde_json::json!(error.message), &error.message, error.code)
        .into_response()
}
