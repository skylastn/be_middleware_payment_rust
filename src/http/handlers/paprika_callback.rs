//! Paprika SNAP callback (`PaprikaService::callback`).
//!
//! Paprika authenticates with a SNAP bearer token plus an `X-SIGNATURE`
//! header. The signature is HMAC-SHA512 over
//! `{METHOD}:{PATH}:{token}:{sha256(body)}:{timestamp}` keyed by the client
//! secret, so the raw body must survive untouched until it is verified.

use laravel::http::{Request, Response};
use laravel::prelude::*;
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::enums::OrderStatus;
use crate::models::Order;
use crate::services::payment::callback_service::CallbackService;
use crate::services::payment::order_service::OrderService;
use crate::services::payment::payment_repository_service::PaymentRepositoryService;
use crate::support::ApiResponse;

/// The success body SNAP expects: `{"responseCode":"2002600","responseMessage":"Success"}`.
fn snap_success() -> Response {
    Json(json!({"responseCode": "2002600", "responseMessage": "Success"})).into_response()
}

/// The SNAP error body, with its HTTP status.
fn snap_error(code: &str, message: &str, status: u16) -> Response {
    tracing::error!(
        response_code = code,
        http_status = status,
        message,
        "Paprika callback rejected"
    );
    let status = laravel::http::StatusCode::from_u16(status).unwrap_or(laravel::http::StatusCode::BAD_REQUEST);

    (
        status,
        Json(json!({"responseCode": code, "responseMessage": message})),
    )
        .into_response()
}

/// `POST /api/paprika/callback`
pub async fn callback_paprika(request: Request) -> laravel::Result<Response> {
    let ip = request.ip().to_string();
    let raw_body = request
        .content()
        .map(|bytes| String::from_utf8_lossy(bytes).into_owned())
        .unwrap_or_default();
    let payload: serde_json::Value = request.json().unwrap_or(serde_json::Value::Null);
    crate::support::LogHelper::send_log(
        "callback_paprika",
        &json!({ "body": payload }),
        None,
        "callback_paprika",
        &ip,
    )
    .await;

    // A bearer token, when sent, must be a live SNAP access token.
    if let Some(bearer) = request.bearer_token()
        && crate::services::RedisService::get_snap_access_token(bearer)
            .await
            .ok()
            .flatten()
            .is_none()
    {
        return Ok(snap_error(
            "4012600",
            "Unauthorized [Invalid or expired access token]",
            401,
        ));
    }

    let reference = string_at(&payload, "originalPartnerReferenceNo")
        .or_else(|| string_at(&payload, "trxId"))
        .or_else(|| string_at(&payload, "originalReferenceNo"));

    let to: laravel::time::Timestamp = laravel::now().into();
    let to = jiff::Timestamp::from_second(to.as_second() + 1).unwrap_or(to);
    let from = to
        .checked_sub(jiff::Span::new().weeks(1))
        .unwrap_or(jiff::Timestamp::UNIX_EPOCH);

    let mut order: Option<Order> = None;
    if let Some(reference) = reference.as_deref().filter(|reference| !reference.is_empty()) {
        order = OrderService::find_recent_by_reference(reference, from, to).await?;
    }
    if order.is_none()
        && let Some(original) = string_at(&payload, "originalReferenceNo")
        && !original.is_empty()
    {
        order = OrderService::find_recent_by_reference(&original, from, to).await?;
    }
    if order.is_none() {
        let value = string_at(&payload, "virtualAccountNo")
            .or_else(|| string_at(&payload, "qrString"))
            .or_else(|| string_at(&payload, "qrContent"));
        if let Some(value) = value.filter(|value| !value.is_empty()) {
            order = OrderService::find_one_by_value(&value).await?;
        }
    }

    let Some(mut order) = order else {
        return Ok(snap_error("4042601", "Transaction Not Found", 404));
    };

    let raw_callback = if payload.is_object() {
        serde_json::to_string(&payload).unwrap_or_default()
    } else {
        raw_body.clone()
    };

    // Missing required fields, except for the VA notify shape which carries an
    // account number or a paid amount instead.
    let has_va_fields = !string_at(&payload, "virtualAccountNo").unwrap_or_default().is_empty()
        || !string_at(&payload, "paidAmount").unwrap_or_default().is_empty();
    if !has_va_fields {
        for field in ["originalPartnerReferenceNo", "latestTransactionStatus", "originalReferenceNo"] {
            if string_at(&payload, field).unwrap_or_default().is_empty() {
                return Ok(snap_error(
                    "4002602",
                    &format!("Missing required field: {field}"),
                    400,
                ));
            }
        }
    }

    let Some(repository) =
        PaymentRepositoryService::resolve("paprika", order.mode.into(), order.payment_repository_id.as_deref()).await?
    else {
        return Ok(snap_error("4042600", "Payment Repository not found", 404));
    };

    // Signature: mandatory headers, timestamp freshness, then the SNAP string-to-sign.
    let Some(signature) = request.header("X-SIGNATURE") else {
        return Ok(snap_error("4012600", "Missing callback signature headers", 401));
    };
    let Some(timestamp) = request.header("X-TIMESTAMP") else {
        return Ok(snap_error("4012600", "Missing callback signature headers", 401));
    };
    let Some(access_token) = request.bearer_token() else {
        return Ok(snap_error("4012600", "Missing callback signature headers", 401));
    };
    if signature.is_empty() || timestamp.is_empty() {
        return Ok(snap_error("4012600", "Missing callback signature headers", 401));
    }

    if !is_fresh_timestamp(timestamp) {
        return Ok(snap_error("4012600", "Unauthorized [Timestamp expired or invalid]", 401));
    }

    let partner_id = request
        .header("X-PARTNER-ID")
        .or(request.header("X-CLIENT-KEY"));
    if let Some(partner_id) = partner_id {
        let allowed: Vec<&str> = [
            repository.credential_str("api_client"),
            repository.credential_str("api_key_paprika"),
        ]
        .into_iter()
        .flatten()
        .collect();

        if !allowed.is_empty() && !allowed.contains(&partner_id) {
            return Ok(snap_error("4012600", "Invalid partner ID", 401));
        }
    }

    let client_secret = repository
        .credential_str("api_secret")
        .or_else(|| repository.credential_str("api_secret_paprika"))
        .unwrap_or_default();
    if client_secret.is_empty() {
        return Ok(snap_error(
            "4012600",
            "API secret not configured for signature verification",
            401,
        ));
    }

    let path = request.path().to_owned();
    let candidate_paths = [path.clone(), path.strip_prefix("/api").unwrap_or(&path).to_owned()];
    let body_hash = hex::encode(Sha256::digest(raw_body.as_bytes()));

    let mut valid = false;
    'outer: for candidate_path in &candidate_paths {
        let string_to_sign = format!(
            "{}:{candidate_path}:{access_token}:{body_hash}:{timestamp}",
            request.method().as_str().to_uppercase()
        );

        if crate::support::signature::hmac_sha512_base64(client_secret.as_bytes(), string_to_sign.as_bytes())
            .is_some_and(|expected| constant_time_eq(expected.as_bytes(), signature.as_bytes()))
        {
            valid = true;
            break 'outer;
        }
    }

    if !valid {
        return Ok(snap_error("4012600", "Invalid signature", 401));
    }

    // Idempotent: checked only after authenticating the caller so an
    // unauthenticated request cannot mutate the order or probe its status.
    if order
        .status
        .is_some_and(|status| status.is_success() || status.is_failed())
    {
        if !raw_callback.is_empty() && order.callback.is_none() {
            let mut fresh = order.clone();
            laravel::model::update!(fresh { callback: Some(raw_callback.clone()) }).await?;
        }
        crate::support::LogHelper::send_log(
            "callback_paprika_idempotent",
            &json!({
                "reference": order.reference,
                "status": order.status.map(|status| status.as_str()),
            }),
            None,
            "callback_paprika_idempotent",
            &ip,
        )
        .await;

        return Ok(snap_success());
    }

    let transaction_status = string_at(&payload, "latestTransactionStatus");
    let status = match transaction_status.as_deref() {
        Some("00") => Some(OrderStatus::Success),
        Some("06") => Some(OrderStatus::Failed),
        Some(_) => None,
        // A VA notify with a paid amount implies success.
        None => Some(OrderStatus::Success),
    };

    let previous_status = order.status;
    let payer_issuer = string_at(&payload, "additionalInfo.payerIssuer").unwrap_or_default();
    let payment_method = if payer_issuer.is_empty() {
        None
    } else {
        crate::models::PaymentMethod::query()
            .filter(crate::models::PaymentMethod::key.eq(payer_issuer.as_str()))
            .first()
            .await?
            .map(|method| method.key)
    };

    let final_status = status.unwrap_or(OrderStatus::Pending);
    // The status change and its history row commit together, as the PHP
    // controller's DB transaction.
    laravel::db::default_connection()?
        .transaction(async |_connection| {
            laravel::model::update!(order {
                status: final_status,
                callback: Some(raw_callback.clone()),
                payment_method: payment_method.clone(),
            })
            .await?;

            if let Some(status) = status {
                OrderService::log_history(
                    &order,
                    status,
                    "WEBHOOK_PAPRIKA",
                    Some(&format!(
                        "Paprika callback received status: {}",
                        transaction_status.as_deref().unwrap_or("SUCCESS")
                    )),
                    Some(&payload),
                    previous_status,
                )
                .await?;
            }

            Ok::<(), laravel::Error>(())
        })
        .await?;

    if let Some(project) = CallbackService::project_for_reference(&order.reference).await? {
        crate::support::LogHelper::send_log(
            "Callback Paprika",
            &payload,
            Some(project.id),
            "callback_order_paprika",
            &ip,
        )
        .await;
        let mut params = json!({
            "merchantOrderId": order.merchant_order_id(),
            "paymentCode": order.payment_method,
            "resultCode": transaction_status.clone().unwrap_or_else(|| "00".into()),
        });
        if let Some(object) = params.as_object_mut()
            && object.get("paymentCode").is_some_and(serde_json::Value::is_null)
        {
            object.insert("paymentCode".into(), serde_json::Value::String(String::new()));
        }
        // The PHP job retries a failed delivery; a direct send would drop it.
        let _ = crate::jobs::SendMerchantCallback {
            token: project.value.clone(),
            params,
            url_callback: project.callback.clone(),
        }
        .dispatch()
        .await;
    } else {
        tracing::warn!(reference = %order.reference, "Paprika callback: Project not found");
    }

    Ok(snap_success())
}

/// `POST /api/paprika/webhook`: the VA/QRIS notify shape, which reuses the
/// callback handler but has no signature headers in some deployments.
pub async fn webhook_paprika(request: Request) -> laravel::Result<Response> {
    callback_paprika(request).await
}

/// Read a dotted path from the payload as a string.
fn string_at(payload: &serde_json::Value, path: &str) -> Option<String> {
    let mut current = payload;
    for part in path.split('.') {
        current = current.get(part)?;
    }

    match current {
        serde_json::Value::String(text) => Some(text.clone()),
        serde_json::Value::Null => None,
        other => Some(other.to_string()),
    }
}

fn is_fresh_timestamp(timestamp: &str) -> bool {
    let normalized = {
        let bytes = timestamp.as_bytes();
        if bytes.len() >= 5 {
            let offset = &timestamp[timestamp.len() - 5..];
            let sign = offset.starts_with('+') || offset.starts_with('-');
            let digits = offset[1..].chars().all(|c| c.is_ascii_digit());
            if sign && digits && !offset.contains(':') {
                format!("{}{}:{}", &timestamp[..timestamp.len() - 5], &offset[..3], &offset[3..])
            } else {
                timestamp.to_owned()
            }
        } else {
            timestamp.to_owned()
        }
    };

    let Ok(parsed) = jiff::Timestamp::strptime("%Y-%m-%dT%H:%M:%S%.f%:z", &normalized)
        .or_else(|_| normalized.parse::<jiff::Timestamp>())
    else {
        return false;
    };
    let now: jiff::Timestamp = laravel::now().into();
    (now.as_second() - parsed.as_second()).abs() <= 300
}

fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    use subtle::ConstantTimeEq as _;

    left.ct_eq(right).into()
}

/// Unused marker keeping the `ApiResponse` import meaningful for the error path.
#[allow(dead_code)]
fn _envelope_marker() -> std::marker::PhantomData<ApiResponse> {
    std::marker::PhantomData
}
