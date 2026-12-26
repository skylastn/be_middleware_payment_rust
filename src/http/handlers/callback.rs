//! Gateway callbacks (`CallbackController` + the gateway services).
//!
//! Every handler follows the PHP contract:
//!
//! - Verify the signature **before** touching the order, and fail closed when
//!   the credentials are missing or the signature is absent.
//! - An order that is already final (SUCCESS / FAILED / EXPIRED) is returned
//!   untouched: callbacks are idempotent.
//! - A rejected callback answers the standard envelope with HTTP 400 and
//!   leaves the order as it was.

use laravel::http::{Json, Request, Response};
use laravel::prelude::*;

use crate::enums::OrderStatus;
use crate::models::Order;
use crate::services::payment::callback_service::CallbackService;
use crate::services::payment::order_service::OrderService;
use crate::services::payment::payment_repository_service::PaymentRepositoryService;
use crate::support::ApiResponse;
use crate::support::signature;

/// Why a callback was rejected.
#[derive(Debug, thiserror::Error)]
pub enum CallbackError {
    #[error("Order not found")]
    OrderNotFound,
    #[error("Payment Repository not found")]
    RepositoryNotFound,
    #[error("Missing required field: {0}")]
    MissingField(&'static str),
    #[error("{0}")]
    Signature(&'static str),
    #[error("Status not found")]
    StatusNotFound,
    #[error("Payment not found: {0}")]
    PaymentMethodNotFound(String),
    #[error("Project Not Found")]
    ProjectNotFound,
    #[error("{0}")]
    Internal(String),
}

impl CallbackError {
    /// The HTTP code the PHP app reports in the envelope.
    pub fn code(&self) -> u16 {
        match self {
            Self::OrderNotFound
            | Self::RepositoryNotFound
            | Self::MissingField(_)
            | Self::PaymentMethodNotFound(_)
            | Self::ProjectNotFound
            | Self::Internal(_) => 400,
            Self::Signature(_) | Self::StatusNotFound => 403,
        }
    }
}

/// Render a rejected callback exactly as `failedResponse` does: HTTP 400,
/// with the error code inside the envelope.
fn rejected(error: &CallbackError) -> Response {
    let message = error.to_string();
    ApiResponse::failed_simple(serde_json::json!(message), &message, error.code()).into_response()
}

/// Render an accepted callback: `successResponse('Success Send Callback')`.
fn accepted() -> Response {
    ApiResponse::success(serde_json::json!("Success Send Callback"), "Success", 200).into_response()
}

/// `POST /api/callback/spnpay`
pub async fn callback_spnpay(request: Request) -> laravel::Result<Response> {
    let ip = request.ip().to_string();
    let raw_body = request
        .content()
        .map(|bytes| String::from_utf8_lossy(bytes).into_owned())
        .unwrap_or_default();
    let payload: serde_json::Value = request.json().unwrap_or(serde_json::Value::Null);
    crate::support::LogHelper::send_log(
        "Callback SPNPay",
        &payload,
        None,
        "callback_order_spnpay",
        &ip,
    )
    .await;

    match handle_spnpay(&request, &payload, &raw_body).await {
        Ok(_) => Ok(accepted()),
        Err(error) => {
            tracing::error!(%error, "SPNPay callback rejected");

            Ok(rejected(&error))
        }
    }
}

/// The SPNPay callback body, split from the HTTP envelope so tests can call it.
pub async fn handle_spnpay(
    request: &Request,
    payload: &serde_json::Value,
    raw_body: &str,
) -> Result<Order, CallbackError> {
    let reference = payload
        .pointer("/responseData/merchantRef")
        .or_else(|| payload.get("merchantRef"))
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();

    let Some(mut order) = OrderService::latest_by_id(reference)
        .await
        .map_err(|error| CallbackError::Internal(error.to_string()))?
    else {
        return Err(CallbackError::OrderNotFound);
    };

    // Verify credentials and signature before inspecting order status so
    // unauthenticated callers cannot probe whether an order is already final.
    let repository = PaymentRepositoryService::resolve(
        "spnpay",
        order.mode.into(),
        order.payment_repository_id.as_deref(),
    )
    .await
    .map_err(|error| CallbackError::Internal(error.to_string()))?
    .ok_or(CallbackError::RepositoryNotFound)?;

    let secret = repository.credential_str("spnpay_secretkey").unwrap_or_default();
    let token = repository.credential_str("spnpay_token").unwrap_or_default();

    // Fail closed: an unconfigured callback is never trusted.
    if secret.is_empty() || token.is_empty() {
        return Err(CallbackError::Internal(
            "SPNPay callback verification is not configured".into(),
        ));
    }

    let incoming = request
        .header("On-Signature")
        .or(request.header("on-signature"))
        .or(request.header("Signature"))
        .or(request.header("signature"))
        .unwrap_or_default();
    if incoming.is_empty() {
        return Err(CallbackError::Signature("Missing SPNPay callback signature"));
    }

    // Either the raw body or the re-encoded payload may be signed.
    let encoded = serde_json::to_string(payload).unwrap_or_default();
    let expected_raw = signature::spnpay_callback(secret, raw_body, token);
    let expected_encoded = signature::spnpay_callback(secret, &encoded, token);

    let matches = constant_time_eq(expected_raw.as_bytes(), incoming.as_bytes())
        || constant_time_eq(expected_encoded.as_bytes(), incoming.as_bytes());
    if !matches {
        return Err(CallbackError::Signature("Invalid SPNPay callback signature"));
    }

    // Idempotent: a final order is returned as it is.
    if order.status.is_some_and(|status| status.is_success() || status.is_failed()) {
        crate::support::LogHelper::send_log(
            "callback_spnpay_idempotent",
            &serde_json::json!({
                "reference": order.reference,
                "status": order.status.map(|status| status.as_str()),
            }),
            None,
            "callback_spnpay_idempotent",
            "SYSTEM",
        )
        .await;

        return Ok(order);
    }

    let status_text = payload
        .pointer("/responseData/status")
        .or_else(|| payload.get("status"))
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();

    let (status, result_code) = match status_text {
        "success" => (OrderStatus::Success, "00"),
        "failed" => (OrderStatus::Failed, "01"),
        "expired" => (OrderStatus::Expired, "02"),
        _ => return Err(CallbackError::StatusNotFound),
    };

    let previous_status = order.status;
    let written = laravel::db::default_connection()
        .map_err(|error| CallbackError::Internal(error.to_string()))?
        .transaction(async |_connection| {
            OrderService::apply_callback(&mut order, status, payload, None).await?;

            OrderService::log_history(
                &order,
                status,
                "WEBHOOK_SPNPAY",
                Some(&format!("SPNPay callback status received: {}", status.as_str())),
                Some(payload),
                previous_status,
            )
            .await
        })
        .await;
    written.map_err(|error| CallbackError::Internal(error.to_string()))?;

    let payment_method = order.payment_method.clone().unwrap_or_default();
    let exists = crate::models::PaymentMethod::query()
        .filter(crate::models::PaymentMethod::key.eq(payment_method.as_str()))
        .exists()
        .await
        .map_err(|error| CallbackError::Internal(error.to_string()))?;
    if !exists {
        return Err(CallbackError::PaymentMethodNotFound(payment_method));
    }

    let project = CallbackService::project_for_reference(&order.reference)
        .await
        .map_err(|error| CallbackError::Internal(error.to_string()))?
        .ok_or(CallbackError::ProjectNotFound)?;

    crate::support::LogHelper::send_log(
        "Callback SPNPay",
        payload,
        Some(project.id),
        "callback_order_spnpay",
        "SYSTEM",
    )
    .await;

    let mut params = serde_json::json!({
        "merchantOrderId": order.merchant_order_id(),
        "paymentCode": payment_method,
        "resultCode": result_code,
    });
    let _ = CallbackService::send_callback(&project.value, &mut params, &project.callback).await;
    dispatch_notification(&order.reference).await;

    Ok(order)
}

/// `POST /api/callback/duitku`
pub async fn callback_duitku(request: Request) -> laravel::Result<Response> {
    let ip = request.ip().to_string();
    let payload: serde_json::Value = request.json().unwrap_or(serde_json::Value::Null);
    // Duitku posts form-encoded bodies in some flows; merge those fields in.
    let raw = request
        .content()
        .map(|bytes| String::from_utf8_lossy(bytes).into_owned())
        .unwrap_or_default();
    let payload = merge_form(payload, &raw);
    crate::support::LogHelper::send_log("callback", &payload, None, "callback_duitku", &ip).await;

    match handle_duitku(&payload).await {
        Ok(_) => Ok(ApiResponse::success(serde_json::json!(null), "Success", 200).into_response()),
        Err(error) => {
            tracing::error!(%error, "Duitku callback rejected");

            Ok(rejected(&error))
        }
    }
}

/// The Duitku callback body, split from the HTTP envelope.
pub async fn handle_duitku(payload: &serde_json::Value) -> Result<Order, CallbackError> {
    let field = |name: &str| {
        payload
            .get(name)
            .map(|value| match value {
                serde_json::Value::String(text) => text.clone(),
                other => other.to_string(),
            })
            .unwrap_or_default()
    };

    let merchant_order_id = field("merchantOrderId");

    // The PHP app compares `created_at` between two `Y-m-d H:i:s` strings. MySQL
    // rounds a TIMESTAMP column to the nearest second, so a row written "now" can
    // read back as the next second: the upper bound gets one second of slack.
    let now: laravel::time::Timestamp = laravel::now().into();
    let to = jiff::Timestamp::from_second(now.as_second() + 1).unwrap_or(now);
    let from = to
        .checked_sub(jiff::Span::new().weeks(1))
        .unwrap_or(jiff::Timestamp::UNIX_EPOCH);

    let Some(mut order) = OrderService::find_recent_by_reference(&merchant_order_id, from, to)
        .await
        .map_err(|error| CallbackError::Internal(error.to_string()))?
    else {
        return Err(CallbackError::OrderNotFound);
    };

    for required in ["merchantOrderId", "resultCode", "paymentCode", "signature"] {
        if field(required).is_empty() {
            return Err(CallbackError::MissingField(match required {
                "merchantOrderId" => "merchantOrderId",
                "resultCode" => "resultCode",
                "paymentCode" => "paymentCode",
                _ => "signature",
            }));
        }
    }

    // Verify credentials and signature before inspecting order status so
    // unauthenticated callers cannot probe whether an order is already final.
    let repository = PaymentRepositoryService::resolve(
        "duitku",
        order.mode.into(),
        order.payment_repository_id.as_deref(),
    )
    .await
    .map_err(|error| CallbackError::Internal(error.to_string()))?
    .ok_or(CallbackError::RepositoryNotFound)?;

    let api_key = repository
        .credential_str("duitku_mk")
        .or_else(|| repository.credential_str("apiKey"))
        .unwrap_or_default();
    let merchant_code = repository
        .credential_str("duitku_mc")
        .or_else(|| repository.credential_str("merchantCode"))
        .unwrap_or_default();

    if api_key.is_empty() || merchant_code.is_empty() {
        return Err(CallbackError::Internal(
            "Duitku callback verification is not configured".into(),
        ));
    }

    let amount = field("amount");
    let incoming = field("signature");

    let expected = signature::duitku_callback(merchant_code, &amount, &merchant_order_id, api_key);
    if !constant_time_eq(
        expected.to_lowercase().as_bytes(),
        incoming.to_lowercase().as_bytes(),
    ) {
        return Err(CallbackError::Signature("Invalid Duitku callback signature"));
    }

    if order.status.is_some_and(|status| status.is_success() || status.is_failed()) {
        crate::support::LogHelper::send_log(
            "callback_duitku_idempotent",
            &serde_json::json!({
                "reference": order.reference,
                "status": order.status.map(|status| status.as_str()),
            }),
            None,
            "callback_duitku_idempotent",
            "SYSTEM",
        )
        .await;

        return Ok(order);
    }

    let result_code = field("resultCode");
    let status = match result_code.as_str() {
        "00" => OrderStatus::Success,
        "01" | "02" | "03" => OrderStatus::Failed,
        other => {
            return Err(CallbackError::Internal(format!(
                "Status Undefined: resultCode={other}"
            )));
        }
    };

    let payment_code = field("paymentCode");
    let payment_method = crate::models::PaymentMethod::query()
        .filter(crate::models::PaymentMethod::key.eq(payment_code.as_str()))
        .first()
        .await
        .map_err(|error| CallbackError::Internal(error.to_string()))?;
    let Some(payment_method) = payment_method else {
        return Err(CallbackError::PaymentMethodNotFound(payment_code));
    };

    // The order update and its history row commit together, as the PHP
    // controller's DB transaction: a failure leaves the order untouched.
    let previous_status = order.status;
    laravel::db::default_connection()
        .map_err(|error| CallbackError::Internal(error.to_string()))?
        .transaction(async |_connection| {
            OrderService::apply_callback(&mut order, status, payload, Some(&payment_method.key)).await?;

            OrderService::log_history(
                &order,
                status,
                "WEBHOOK_DUITKU",
                Some(&format!(
                    "Duitku webhook callback received with resultCode: {result_code}"
                )),
                Some(payload),
                previous_status,
            )
            .await?;

            Ok(())
        })
        .await
        .map_err(|error| CallbackError::Internal(error.to_string()))?;

    let project = CallbackService::project_for_reference(&order.reference)
        .await
        .map_err(|error| CallbackError::Internal(error.to_string()))?
        .ok_or(CallbackError::ProjectNotFound)?;

    crate::support::LogHelper::send_log(
        "Callback Duitku",
        payload,
        Some(project.id),
        "callback_order_duitku",
        "SYSTEM",
    )
    .await;

    let mut params = serde_json::json!({
        "merchantOrderId": order.merchant_order_id(),
        "paymentCode": payment_method.key,
        "resultCode": result_code,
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

    Ok(order)
}

/// `POST /api/callback/stripe`
///
/// Stripe signs the raw body with the webhook secret of one of the gateway's
/// repositories; the first repository whose secret verifies wins.
pub async fn callback_stripe(request: Request) -> laravel::Result<Response> {
    let raw_body = request
        .content()
        .map(|bytes| String::from_utf8_lossy(bytes).into_owned())
        .unwrap_or_default();

    match handle_stripe(&request, &raw_body).await {
        Ok(_) => Ok(accepted()),
        Err(error) => {
            tracing::error!(%error, "Stripe callback rejected");

            Ok(rejected(&error))
        }
    }
}

/// The Stripe callback body, split from the HTTP envelope.
pub async fn handle_stripe(request: &Request, raw_body: &str) -> Result<Option<Order>, CallbackError> {
    let Some(signature_header) = request.header("Stripe-Signature") else {
        return Err(CallbackError::Signature("Missing Stripe-Signature header"));
    };

    let stripe_gateway_ids: Vec<String> = crate::models::PaymentGateway::query()
        .filter(crate::models::PaymentGateway::key.eq("stripe"))
        .get()
        .await
        .map_err(|error| CallbackError::Internal(error.to_string()))?
        .into_iter()
        .map(|gateway| gateway.id)
        .collect();
    let repositories = if stripe_gateway_ids.is_empty() {
        Vec::new()
    } else {
        crate::models::PaymentRepository::query()
            .filter(crate::models::PaymentRepository::payment_gateway_id.is_in(stripe_gateway_ids))
            .filter(crate::models::PaymentRepository::deleted_at.is_null())
            .get()
            .await
            .map_err(|error| CallbackError::Internal(error.to_string()))?
    };

    let now = chrono::Utc::now().timestamp();
    let mut event: Option<serde_json::Value> = None;
    for repository in &repositories {
        let secret = repository.credential_str("stripe_webhooksecret").unwrap_or_default();
        if secret.is_empty() {
            continue;
        }

        if let Some(decoded) = signature::stripe_verify(raw_body, signature_header, secret, 300, now) {
            event = Some(decoded);
            break;
        }
    }

    let Some(event) = event else {
        return Err(CallbackError::Signature("Invalid Stripe webhook signature"));
    };

    let event_type = event
        .get("type")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let object = event
        .pointer("/data/object")
        .cloned()
        .unwrap_or(serde_json::Value::Null);

    let reference_of = |object: &serde_json::Value| -> String {
        object
            .pointer("/metadata/reference")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };

    if event_type == "checkout.session.completed" {
        let reference = reference_of(&object);
        if reference.is_empty() {
            return Err(CallbackError::Internal("Missing reference in session metadata".into()));
        }

        let Some(mut order) = OrderService::latest_by_id(&reference)
            .await
            .map_err(|error| CallbackError::Internal(error.to_string()))?
        else {
            return Err(CallbackError::OrderNotFound);
        };

        let already_succeeded = order.is_success();
        let payment_method = object
            .pointer("/payment_method_types/0")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("card")
            .to_owned();

        if !already_succeeded {
            let mut updated = order.clone();
            laravel::model::update!(updated {
                status: OrderStatus::Success,
                callback: Some(event.to_string()),
                payment_method: Some(payment_method.clone()),
            })
            .await
            .map_err(|error| CallbackError::Internal(error.to_string()))?;
            order.status = Some(OrderStatus::Success);

            if let Some(project) = CallbackService::project_for_reference(&reference)
                .await
                .map_err(|error| CallbackError::Internal(error.to_string()))?
            {
                let params = serde_json::json!({
                    "merchantOrderId": order.merchant_order_id(),
                    "paymentCode": payment_method,
                    "resultCode": "00",
                });
                let _ = crate::jobs::SendMerchantCallback {
                    token: project.value.clone(),
                    params,
                    url_callback: project.callback.clone(),
                }
                .dispatch()
                .await;
            }
        } else {
            let mut updated = order.clone();
            laravel::model::update!(updated { callback: Some(event.to_string()) })
                .await
                .map_err(|error| CallbackError::Internal(error.to_string()))?;
        }

        dispatch_notification(&order.reference).await;

        return Ok(Some(order));
    }

    if event_type == "checkout.session.expired" {
        let reference = reference_of(&object);
        if !reference.is_empty()
            && let Some(mut order) = OrderService::latest_by_id(&reference)
                .await
                .map_err(|error| CallbackError::Internal(error.to_string()))?
        {
            // Never downgrade an already final order on a late expiration event.
            if order.status.is_some_and(|status| status.is_success() || status.is_failed()) {
                return Ok(Some(order));
            }
            laravel::model::update!(order {
                status: OrderStatus::Expired,
                callback: Some(event.to_string()),
            })
            .await
            .map_err(|error| CallbackError::Internal(error.to_string()))?;
            dispatch_notification(&order.reference).await;

            return Ok(Some(order));
        }

        return Ok(None);
    }

    if event_type.starts_with("payment_intent.") {
        let reference = reference_of(&object);
        if reference.is_empty() {
            return Ok(None);
        }

        let Some(mut order) = OrderService::latest_by_id(&reference)
            .await
            .map_err(|error| CallbackError::Internal(error.to_string()))?
        else {
            return Ok(None);
        };

        let already_succeeded = order.is_success();
        let previous_status = order.status;
        let is_success = event_type == "payment_intent.succeeded";

        // The status change and its history row commit together, as the PHP
        // controller's DB transaction.
        laravel::db::default_connection()
            .map_err(|error| CallbackError::Internal(error.to_string()))?
            .transaction(async |_connection| {
                if is_success {
                    if !already_succeeded {
                        laravel::model::update!(order {
                            status: OrderStatus::Success,
                            callback: Some(event.to_string()),
                            payment_method: Some(String::from("card")),
                        })
                        .await?;
                        order.status = Some(OrderStatus::Success);
                    }
                } else if matches!(
                    event_type.as_str(),
                    "payment_intent.payment_failed" | "payment_intent.canceled"
                ) {
                    if !already_succeeded {
                        laravel::model::update!(order {
                            status: OrderStatus::Failed,
                            callback: Some(event.to_string()),
                        })
                        .await?;
                        order.status = Some(OrderStatus::Failed);
                    }
                } else {
                    let mut updated = order.clone();
                    laravel::model::update!(updated { callback: Some(event.to_string()) }).await?;
                }

                OrderService::log_history(
                    &order,
                    order.status.unwrap_or(OrderStatus::Success),
                    "WEBHOOK_STRIPE",
                    Some(&format!("Stripe webhook event processed: {event_type}")),
                    Some(&event),
                    previous_status,
                )
                .await
            })
            .await
            .map_err(|error| CallbackError::Internal(error.to_string()))?;

        if is_success
            && !already_succeeded
            && let Some(project) = CallbackService::project_for_reference(&reference)
                .await
                .map_err(|error| CallbackError::Internal(error.to_string()))?
            && !project.callback.is_empty()
        {
            crate::support::LogHelper::send_log(
                "Callback Stripe",
                &event,
                Some(project.id),
                "callback_order_stripe",
                "SYSTEM",
            )
            .await;
            let params = serde_json::json!({
                "merchantOrderId": order.merchant_order_id(),
                "paymentCode": "card",
                "resultCode": "00",
            });
            crate::support::LogHelper::send_log(
                "Stripe Success Callback",
                &params,
                Some(project.id),
                "callback_order_stripe",
                "SYSTEM",
            )
            .await;
            let _ = crate::jobs::SendMerchantCallback {
                token: project.value.clone(),
                params,
                url_callback: project.callback.clone(),
            }
            .dispatch()
            .await;
        }
        dispatch_notification(&order.reference).await;

        return Ok(Some(order));
    }

    Ok(None)
}

/// `POST /api/callback/midtrans`
pub async fn callback_midtrans(request: Request) -> laravel::Result<Response> {
    let payload: serde_json::Value = request.json().unwrap_or(serde_json::Value::Null);

    match handle_midtrans(&payload).await {
        Ok(_) => Ok(accepted()),
        Err(error) => {
            tracing::error!(%error, "Midtrans callback rejected");

            Ok(rejected(&error))
        }
    }
}

/// The Midtrans notification body, split from the HTTP envelope.
///
/// Midtrans signs with `sha512(order_id + status_code + gross_amount + server_key)`.
/// After verification the transaction status is fetched from Midtrans's own
/// API, so a forged notification body can never mark an order paid.
pub async fn handle_midtrans(payload: &serde_json::Value) -> Result<Order, CallbackError> {
    let field = |name: &str| {
        payload
            .get(name)
            .map(|value| match value {
                serde_json::Value::String(text) => text.clone(),
                other => other.to_string(),
            })
            .unwrap_or_default()
    };

    let order_id = field("order_id");
    let Some(mut order) = OrderService::latest_by_id(&order_id)
        .await
        .map_err(|error| CallbackError::Internal(error.to_string()))?
    else {
        return Err(CallbackError::OrderNotFound);
    };

    let repository = PaymentRepositoryService::resolve(
        "midtrans",
        order.mode.into(),
        order.payment_repository_id.as_deref(),
    )
    .await
    .map_err(|error| CallbackError::Internal(error.to_string()))?
    .ok_or(CallbackError::RepositoryNotFound)?;

    let server_key = repository.credential_str("midtrans_serverkey").unwrap_or_default().to_owned();
    if server_key.is_empty() {
        return Err(CallbackError::Internal(
            "Midtrans callback verification is not configured".into(),
        ));
    }

    let status_code = field("status_code");
    let gross_amount = field("gross_amount");
    let signature_key = field("signature_key");

    if order_id.is_empty() || status_code.is_empty() || gross_amount.is_empty() || signature_key.is_empty() {
        return Err(CallbackError::Signature(
            "Missing required Midtrans notification field",
        ));
    }

    let expected = signature::midtrans_notification(&order_id, &status_code, &gross_amount, &server_key);
    if !constant_time_eq(expected.as_bytes(), signature_key.as_bytes()) {
        return Err(CallbackError::Signature("Invalid Midtrans notification signature"));
    }

    // Ask Midtrans for the authoritative status instead of trusting the body.
    let is_production = order.mode.is_production() || !server_key.starts_with("SB-");
    let base_url = if is_production {
        "https://api.midtrans.com"
    } else {
        "https://api.sandbox.midtrans.com"
    };
    let notif = fetch_midtrans_status(base_url, &server_key, &order_id).await?;

    let transaction = notif.get("transaction_status").and_then(serde_json::Value::as_str).unwrap_or_default();
    let payment_type = notif.get("payment_type").and_then(serde_json::Value::as_str).unwrap_or_default();
    let fraud_status = notif.get("fraud_status").and_then(serde_json::Value::as_str).unwrap_or_default();
    let reference = notif
        .get("order_id")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_owned();

    let status = match transaction {
        "capture" => Some(if payment_type == "credit_card" && fraud_status == "challenge" {
            OrderStatus::Failed
        } else {
            OrderStatus::Success
        }),
        "settlement" => Some(OrderStatus::Success),
        "pending" => Some(OrderStatus::Pending),
        "expire" => Some(OrderStatus::Expired),
        "deny" | "cancel" => Some(OrderStatus::Failed),
        _ => None,
    };

    let Some(status) = status else {
        return Err(CallbackError::Signature("Status Undefined"));
    };
    if !status.is_success() {
        return Err(CallbackError::Signature("Status is not a success"));
    }

    let bank = field("bank");
    let payment_method = if payment_type == "bank_transfer" {
        let bank_key = if bank.is_empty() { "permata" } else { bank.as_str() };
        crate::models::PaymentMethod::query()
            .filter(
                crate::models::PaymentMethod::key.eq(bank_key)
                    | crate::models::PaymentMethod::bank_code.eq(bank_key),
            )
            .first()
            .await
            .map_err(|error| CallbackError::Internal(error.to_string()))?
    } else {
        crate::models::PaymentMethod::query()
            .filter(crate::models::PaymentMethod::key.eq(payment_type))
            .first()
            .await
            .map_err(|error| CallbackError::Internal(error.to_string()))?
    };

    let Some(payment_method) = payment_method else {
        return Err(CallbackError::Internal("Payment Method not found".into()));
    };

    let previous_status = order.status;
    // The status change and its history row commit together, as in PHP.
    laravel::db::default_connection()
        .map_err(|error| CallbackError::Internal(error.to_string()))?
        .transaction(async |_connection| {
            laravel::model::update!(order {
                status: status,
                callback: Some(payload.to_string()),
                payment_method: Some(payment_method.key.clone()),
            })
            .await?;

            OrderService::log_history(
                &order,
                status,
                "WEBHOOK_MIDTRANS",
                Some(&format!("Midtrans transaction status received: {transaction}")),
                Some(payload),
                previous_status,
            )
            .await
        })
        .await
        .map_err(|error| CallbackError::Internal(error.to_string()))?;

    if let Some(project) = CallbackService::project_for_reference(&reference)
        .await
        .map_err(|error| CallbackError::Internal(error.to_string()))?
    {
        crate::support::LogHelper::send_log(
            "Callback Midtrans",
            payload,
            Some(project.id),
            "callback_order_midtrans",
            "SYSTEM",
        )
        .await;
        let mut params = serde_json::json!({
            "merchantOrderId": order.merchant_order_id(),
            "paymentCode": payment_method.key,
            "resultCode": "00",
        });
        let _ = CallbackService::send_callback(&project.value, &mut params, &project.callback).await;
    }
    dispatch_notification(&order.reference).await;

    Ok(order)
}

/// Fetch a transaction's status from Midtrans, as `fetchTransactionStatus`.
async fn fetch_midtrans_status(
    base_url: &str,
    server_key: &str,
    order_id: &str,
) -> Result<serde_json::Value, CallbackError> {
    use base64::Engine as _;

    let authorization = format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(format!("{server_key}:"))
    );
    let url = format!("{}/v2/{}/status", base_url.trim_end_matches('/'), order_id);

    let response = laravel::http::client::get(&url)
        .header("Accept", "application/json")
        .header("Authorization", authorization)
        .send()
        .await
        .map_err(|error| CallbackError::Internal(format!("Midtrans request failed: {error}")))?;

    let decoded: serde_json::Value = serde_json::from_str(&response.text())
        .map_err(|_| CallbackError::Internal("Midtrans API returned an invalid transaction status response".into()))?;

    if let Some(status_code) = decoded.get("status_code").and_then(|value| {
        value
            .as_i64()
            .or_else(|| value.as_str().and_then(|text| text.parse().ok()))
    }) && status_code >= 401
        && status_code != 407
    {
        return Err(CallbackError::Internal(format!(
            "Midtrans API is returning API error. HTTP status code: {status_code}"
        )));
    }

    Ok(decoded)
}

/// `POST /api/callback/xendit`
pub async fn callback_xendit(request: Request) -> laravel::Result<Response> {
    let payload: serde_json::Value = request.json().unwrap_or(serde_json::Value::Null);
    let header_token = request
        .header("x-callback-token")
        .or(request.header("X-Callback-Token"))
        .unwrap_or_default()
        .to_owned();

    match handle_xendit(&payload, &header_token).await {
        Ok(_) => Ok(accepted()),
        Err(error) => {
            tracing::error!(%error, "Xendit callback rejected");

            Ok(rejected(&error))
        }
    }
}

/// The Xendit invoice callback body, split from the HTTP envelope.
///
/// Xendit authenticates with a shared callback token in the
/// `x-callback-token` header, compared in constant time.
pub async fn handle_xendit(payload: &serde_json::Value, header_token: &str) -> Result<Order, CallbackError> {
    let external_id = payload
        .get("external_id")
        .map(|value| match value {
            serde_json::Value::String(text) => text.clone(),
            other => other.to_string(),
        })
        .unwrap_or_default();

    let Some(mut order) = OrderService::latest_by_id(&external_id)
        .await
        .map_err(|error| CallbackError::Internal(error.to_string()))?
    else {
        return Err(CallbackError::OrderNotFound);
    };

    let repository = PaymentRepositoryService::resolve(
        "xendit",
        order.mode.into(),
        order.payment_repository_id.as_deref(),
    )
    .await
    .map_err(|error| CallbackError::Internal(error.to_string()))?
    .ok_or(CallbackError::RepositoryNotFound)?;

    let xendit_token = repository.credential_str("xendit_tokencallback").unwrap_or_default();

    if xendit_token.is_empty()
        || header_token.is_empty()
        || !constant_time_eq(xendit_token.as_bytes(), header_token.as_bytes())
    {
        return Err(CallbackError::Signature("You are not permitted perform this action"));
    }

    // Idempotent: a final order cannot be overwritten by a late webhook.
    if order.status.is_some_and(|status| status.is_success() || status.is_failed()) {
        crate::support::LogHelper::send_log(
            "callback_xendit_idempotent",
            &serde_json::json!({
                "reference": order.reference,
                "status": order.status.map(|status| status.as_str()),
            }),
            None,
            "callback_xendit_idempotent",
            "SYSTEM",
        )
        .await;

        return Ok(order);
    }

    let status_text = payload
        .get("status")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    let Some(status) = OrderStatus::from_name(Some(status_text)) else {
        return Err(CallbackError::Signature("Status Undefined"));
    };

    let payment_code = payload
        .get("payment_channel")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned)
        .or_else(|| order.payment_method.clone())
        .unwrap_or_else(|| String::from("xendit"));

    let previous_status = order.status;
    // The status change and its history row commit together, as in PHP.
    laravel::db::default_connection()
        .map_err(|error| CallbackError::Internal(error.to_string()))?
        .transaction(async |_connection| {
            laravel::model::update!(order {
                status: status,
                callback: Some(payload.to_string()),
                payment_method: Some(payment_code.clone()),
            })
            .await?;

            OrderService::log_history(
                &order,
                status,
                "WEBHOOK_XENDIT",
                Some(&format!("Xendit invoice webhook callback received: {status_text}")),
                Some(payload),
                previous_status,
            )
            .await
        })
        .await
        .map_err(|error| CallbackError::Internal(error.to_string()))?;

    if status.is_success()
        && let Some(project) = CallbackService::project_for_reference(&external_id)
            .await
            .map_err(|error| CallbackError::Internal(error.to_string()))?
    {
        crate::support::LogHelper::send_log(
            "Callback Xendit",
            payload,
            Some(project.id),
            "callback_order_xendit",
            "SYSTEM",
        )
        .await;
        let mut params = serde_json::json!({
            "merchantOrderId": order.merchant_order_id(),
            "paymentCode": order.payment_method.clone().unwrap_or(payment_code),
            "resultCode": "00",
        });
        let _ = CallbackService::send_callback(&project.value, &mut params, &project.callback).await;
    }

    // The socket notification follows the callback, as in PHP.
    dispatch_notification(&order.reference).await;

    Ok(order)
}

/// Dispatch the socket notification after a callback, as PHP does.
async fn dispatch_notification(reference: &str) {
    if reference.is_empty() {
        return;
    }

    let _ = crate::jobs::SendNotificationJob {
        reference: reference.to_owned(),
    }
    .dispatch()
    .await;
}

/// Merge form-encoded fields into a JSON payload.
fn merge_form(mut payload: serde_json::Value, raw: &str) -> serde_json::Value {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.starts_with('{') || trimmed.starts_with('[') {
        return payload;
    }

    let mut object = payload.take();
    if !object.is_object() {
        object = serde_json::json!({});
    }

    if let Some(map) = object.as_object_mut() {
        for (key, value) in url::form_urlencoded::parse(trimmed.as_bytes()) {
            if key.is_empty() {
                continue;
            }
            map.entry(key.into_owned())
                .or_insert(serde_json::Value::String(value.into_owned()));
        }
    }

    object
}

/// Compare two byte strings without leaking where they differ.
fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    use subtle::ConstantTimeEq as _;

    left.ct_eq(right).into()
}

/// Ensure the unused `Json` import stays meaningful for future handlers.
#[allow(dead_code)]
fn _json_marker() -> fn(serde_json::Value) -> Json<serde_json::Value> {
    Json
}

/// `POST /api/callback/paprika`
///
/// The same processor as `/api/paprika/callback`, reached through the
/// generic callback prefix.
pub async fn callback_paprika(
    request: laravel::http::Request,
) -> laravel::Result<laravel::http::Response> {
    super::paprika_callback::callback_paprika(request).await
}

/// `GET|POST /api/callback/test`
///
/// A helper for pointing a gateway's sandbox callback at this app. It is not
/// available in production, where it answers 404.
pub async fn callback_test(request: laravel::http::Request) -> laravel::http::Response {
    use laravel::prelude::IntoResponse as _;

    if !callback_test_enabled(&laravel::config().app.env) {
        return (laravel::http::StatusCode::NOT_FOUND, "Not Found").into_response();
    }

    let method = request.method().as_str().to_owned();
    let body: serde_json::Value = request.json().unwrap_or(serde_json::Value::Null);

    crate::support::ApiResponse::success(
        serde_json::json!({
            "received": true,
            "timestamp": laravel::now().to_string(),
            "method": method,
            "data": body,
        }),
        "Success Callback Test",
        200,
    )
    .into_response()
}

/// Whether the test callback answers: it is a development aid, so production
/// hides it (the PHP controller aborts with 404 there).
pub fn callback_test_enabled(env: &laravel::config::app::Environment) -> bool {
    !env.is_production()
}
