//! Bank Artha Graha Internasional SNAP endpoints (`BankAgiController`).
//!
//! AGI speaks BI SNAP: a B2B access token is issued against an RSA-signed
//! handshake, and every callback is authenticated with an HMAC-SHA512 signature
//! over `METHOD:path:token:sha256(body):timestamp` keyed by the Base64
//! `client_secret`.
//!
//! Error bodies use AGI's own `{responseCode, responseMessage}` shape, not the
//! application envelope, and the HTTP status is the one the bank expects.

use laravel::http::{Json, Request, Response, StatusCode};
use laravel::prelude::*;
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::enums::OrderStatus;
use crate::models::{Order, PaymentRepository};
use crate::services::payment::payment_repository_service::PaymentRepositoryService;
use crate::support::signature;

/// Access tokens live for 15 minutes, as the PHP service.
pub const TOKEN_TTL: u64 = 900;
/// Largest accepted callback body.
pub const MAX_BODY_BYTES: usize = 65_536;
/// Accepted clock skew of `X-TIMESTAMP`.
pub const TIMESTAMP_TOLERANCE_SECONDS: i64 = 300;

/// An AGI error: a SNAP response code, a message, and its HTTP status.
#[derive(Debug, Clone, thiserror::Error)]
#[error("{message}")]
pub struct AgiError {
    pub response_code: String,
    pub message: String,
    pub http_status: u16,
}

impl AgiError {
    fn new(response_code: impl Into<String>, message: impl Into<String>, http_status: u16) -> Self {
        Self {
            response_code: response_code.into(),
            message: message.into(),
            http_status,
        }
    }

    fn to_response(&self) -> Response {
        tracing::error!(
            response_code = %self.response_code,
            http_status = self.http_status,
            message = %self.message,
            "Bank AGI request failed"
        );
        let status = StatusCode::from_u16(self.http_status).unwrap_or(StatusCode::BAD_REQUEST);

        (
            status,
            Json(json!({
                "responseCode": self.response_code,
                "responseMessage": self.message,
            })),
        )
            .into_response()
    }
}

/// Redis key of a stored AGI access token.
fn token_key(token: &str) -> String {
    let hash = hex::encode(Sha256::digest(token.as_bytes()));

    format!("agi:snap_token:{hash}")
}

/// `POST /api/bank/agi/access-token`
///
/// AGI signs `clientKey|timestamp` with its private key; the repository's
/// `bank_public_key` verifies it. A valid handshake stores a bearer token in
/// Redis for [`TOKEN_TTL`] seconds.
pub async fn access_token(request: Request) -> Response {
    let ip = request.ip().to_string();
    crate::support::LogHelper::send_log(
        "Access Token AGI",
        &json!({
            "client_key": request.header("X-CLIENT-KEY"),
            "timestamp": request.header("X-TIMESTAMP"),
        }),
        None,
        "access_token_agi",
        &ip,
    )
    .await;

    match issue_access_token(&request).await {
        Ok(response) => {
            crate::support::LogHelper::send_log(
                "Response Access Token AGI",
                &response,
                None,
                "response_access_token_agi",
                &ip,
            )
            .await;
            Json(response).into_response()
        }
        Err(error) => error.to_response(),
    }
}

async fn issue_access_token(request: &Request) -> Result<serde_json::Value, AgiError> {
    let client_key = required_header(request, "X-CLIENT-KEY", "73")?;
    let timestamp = required_header(request, "X-TIMESTAMP", "73")?;
    let signature_value = required_header(request, "X-SIGNATURE", "73")?;
    validate_timestamp(&timestamp, "73")?;

    let repository = PaymentRepositoryService::by_snap_client_key(&client_key)
        .await
        .map_err(|_| AgiError::new("5007301", "Internal Server Error", 500))?
        .ok_or_else(|| AgiError::new("4017300", "Unauthorized [Unknown Client Key]", 401))?;

    if repository.credential_str("client_key") != Some(client_key.as_str()) {
        return Err(AgiError::new("4017300", "Unauthorized [Invalid Client Key]", 401));
    }

    let public_key = repository.credential_str("bank_public_key").unwrap_or_default();
    if public_key.is_empty() {
        return Err(AgiError::new(
            "4017300",
            "Unauthorized [Signature]",
            401,
        ));
    }

    let verified = signature::verify_rsa_sha256(
        &format!("{client_key}|{timestamp}"),
        &signature_value,
        public_key,
    )
    .unwrap_or(false);
    if !verified {
        return Err(AgiError::new("4017300", "Unauthorized [Signature]", 401));
    }

    // 32 random bytes, hex encoded, as the PHP service.
    // The generator is not `Send`, so it is scoped before any await.
    let token = {
        use rand::RngExt as _;
        let mut rng = rand::rng();
        let bytes: Vec<u8> = (0..32).map(|_| rng.random::<u8>()).collect();
        hex::encode(bytes)
    };

    let stored = serde_json::json!({
        "repository_id": repository.id,
        "client_key": client_key,
    });
    crate::services::RedisService::set_json(&token_key(&token), &stored, Some(TOKEN_TTL))
        .await
        .map_err(|_| AgiError::new("5007301", "Internal Server Error", 500))?;

    Ok(json!({
        "responseCode": "2007300",
        "responseMessage": "Successful",
        "accessToken": token,
        "tokenType": "Bearer",
        "expiresIn": TOKEN_TTL.to_string(),
    }))
}

/// `POST /api/bank/agi/notify-va`
///
/// The PHP app answers 501: AGI Virtual Account notification documentation is
/// not available yet, and guessing the contract would be worse than refusing.
pub async fn notify_va() -> Response {
    (
        StatusCode::NOT_IMPLEMENTED,
        Json(json!({
            "responseCode": "5012500",
            "responseMessage": "AGI Virtual Account notifications are not supported. Virtual Account documentation is required.",
        })),
    )
        .into_response()
}

/// `POST /api/bank/agi/notify-qris`
pub async fn notify_qris(request: Request) -> Response {
    let ip = request.ip().to_string();
    let body_preview: serde_json::Value = request.json().unwrap_or(serde_json::Value::Null);
    crate::support::LogHelper::send_log(
        "Callback AGI",
        &json!({
            "body": body_preview,
        }),
        None,
        "callback_agi",
        &ip,
    )
    .await;

    match process_qris_callback(&request).await {
        Ok(response) => {
            crate::support::LogHelper::send_log(
                "Response Callback AGI",
                &response,
                None,
                "response_callback_agi",
                &ip,
            )
            .await;
            Json(response).into_response()
        }
        Err(error) => error.to_response(),
    }
}

pub async fn process_qris_callback(request: &Request) -> Result<serde_json::Value, AgiError> {
    let raw_body = request
        .content()
        .map(|bytes| String::from_utf8_lossy(bytes).into_owned())
        .unwrap_or_default();

    validate_payload(request.header("Content-Type"), &raw_body, "19")?;

    let payload: serde_json::Value = serde_json::from_str(&raw_body)
        .map_err(|_| AgiError::new("4001901", "Invalid Field Format [body]", 400))?;

    // Field validation, as the controller's `$request->validate([...])`.
    let original_reference_no = payload
        .get("originalReferenceNo")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    if original_reference_no.is_empty() {
        return Err(AgiError::new(
            "4001902",
            "Invalid Mandatory Field [originalReferenceNo]",
            400,
        ));
    }
    if original_reference_no.len() > 128 {
        return Err(AgiError::new(
            "4001901",
            "Invalid Field Format [originalReferenceNo]",
            400,
        ));
    }

    let transaction_status = payload
        .get("latestTransactionStatus")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    if !matches!(transaction_status, "00" | "01" | "02" | "03" | "04" | "05" | "06" | "07") {
        return Err(AgiError::new(
            "4001902",
            "Invalid Mandatory Field [latestTransactionStatus]",
            400,
        ));
    }

    for (field, max_len) in [("merchantId", 64), ("merchantUser", 64), ("billNumber", 128)] {
        let value = payload
            .pointer(&format!("/additionalInfo/{field}"))
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default();
        if value.is_empty() {
            return Err(AgiError::new(
                "4001902",
                format!("Invalid Mandatory Field [additionalInfo.{field}]"),
                400,
            ));
        }
        if value.len() > max_len {
            return Err(AgiError::new(
                "4001901",
                format!("Invalid Field Format [additionalInfo.{field}]"),
                400,
            ));
        }
    }

    if let Some(amount_obj) = payload.get("amount") {
        let Some(amount_map) = amount_obj.as_object() else {
            return Err(AgiError::new("4001901", "Invalid Field Format [amount]", 400));
        };
        let Some(raw_value) = amount_map.get("value") else {
            return Err(AgiError::new("4001902", "Invalid Mandatory Field [amount.value]", 400));
        };
        if !is_valid_amount_value(raw_value) {
            return Err(AgiError::new("4001901", "Invalid Field Format [amount.value]", 400));
        }
        let Some(currency) = amount_map.get("currency").and_then(serde_json::Value::as_str) else {
            return Err(AgiError::new("4001902", "Invalid Mandatory Field [amount.currency]", 400));
        };
        if currency != "IDR" {
            return Err(AgiError::new("4001901", "Invalid Field Format [amount.currency]", 400));
        }
    }

    let repository = authenticate_callback(request, &raw_body).await?;

    let bill_number = payload
        .pointer("/additionalInfo/billNumber")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();

    let Some(order) = Order::query()
        .filter(Order::payment_repository_id.eq(repository.id.clone()))
        .filter(Order::gateway_bill_number.eq(bill_number))
        .first()
        .await
        .map_err(|_| AgiError::new("5001901", "Internal Server Error", 500))?
    else {
        return Err(AgiError::new("4041901", "Transaction Not Found", 404));
    };

    // The callback must describe the same merchant as the order's original
    // request, so a leaked bill number alone cannot settle someone's order.
    let original: serde_json::Value = order
        .request
        .as_deref()
        .and_then(|raw| serde_json::from_str(raw).ok())
        .unwrap_or(serde_json::Value::Null);

    let same_merchant = payload.pointer("/additionalInfo/merchantId")
        == original.get("merchantId")
        && payload.pointer("/additionalInfo/merchantUser") == original.pointer("/additionalInfo/merchantUser");
    if !same_merchant {
        return Err(AgiError::new("4011900", "Unauthorized [Merchant]", 401));
    }

    if let Some(amount) = payload.get("amount")
        && (format_amount(amount.get("value"))
            != original
                .pointer("/amount/value")
                .map(|value| value.as_str().unwrap_or_default().to_owned())
                .unwrap_or_default()
            || amount.get("currency").and_then(serde_json::Value::as_str) != Some("IDR"))
    {
        return Err(AgiError::new("4001901", "Invalid Field Format [amount]", 400));
    }

    let status = map_callback_status(transaction_status);
    if should_ignore_status_transition(order.status, status) {
        return Ok(json!({"responseCode": "2001900", "responseMessage": "Success"}));
    }

    // The PHP app hands the persistence to ProcessAgiCallbackJob after the
    // response is committed, so the bank doesn't wait on the order row. The
    // job echoes the same work; in the testing environment `sync` runs it
    // inline.
    if let Some(status) = status {
        crate::jobs::ProcessAgiCallbackJob {
            raw_body: raw_body.clone(),
            order_id: order.id.clone(),
            status,
        }
        .dispatch()
        .await
        .map_err(|_| AgiError::new("5001901", "Internal Server Error", 500))?;
    }

    Ok(json!({"responseCode": "2001900", "responseMessage": "Success"}))
}

/// Authenticate an inbound AGI callback, returning its repository.
async fn authenticate_callback(request: &Request, raw_body: &str) -> Result<PaymentRepository, AgiError> {
    let _partner_id = required_header(request, "X-PARTNER-ID", "19")?;
    let timestamp = required_header(request, "X-TIMESTAMP", "19")?;
    let signature_value = required_header(request, "X-SIGNATURE", "19")?;
    let external_id = required_header(request, "X-EXTERNAL-ID", "19")?;
    let channel_id = required_header(request, "CHANNEL-ID", "19")?;
    validate_timestamp(&timestamp, "19")?;

    if !valid_required(&external_id, 64) || !valid_required(&channel_id, 32) {
        return Err(AgiError::new(
            "4001901",
            "Invalid Field Format [X-EXTERNAL-ID or CHANNEL-ID]",
            400,
        ));
    }

    let Some(token) = request.bearer_token() else {
        return Err(AgiError::new("4011903", "Token Not Found (B2B)", 401));
    };
    if token.len() > 128 {
        return Err(AgiError::new("4011901", "Invalid Token (B2B)", 401));
    }

    let stored = crate::services::RedisService::get_json::<serde_json::Value>(&token_key(token))
        .await
        .map_err(|_| AgiError::new("5001901", "Internal Server Error", 500))?;
    let Some(repository_id) = stored
        .as_ref()
        .and_then(|stored| stored.get("repository_id"))
        .and_then(serde_json::Value::as_str)
    else {
        return Err(AgiError::new("4011901", "Invalid Token (B2B)", 401));
    };

    let Some(repository) = PaymentRepositoryService::by_id(repository_id)
        .await
        .map_err(|_| AgiError::new("5001901", "Internal Server Error", 500))?
    else {
        return Err(AgiError::new("4011901", "Invalid Token (B2B)", 401));
    };

    let secret = repository.credential_str("client_secret").unwrap_or_default();
    if secret.is_empty() {
        return Err(AgiError::new("5001901", "Internal Server Error", 500));
    }

    let expected = signature::bank_agi_symmetric(
        secret,
        request.method().as_str(),
        request.path(),
        token,
        raw_body,
        &timestamp,
    )
    .map_err(|_| AgiError::new("5001901", "Internal Server Error", 500))?;

    if !constant_time_eq(expected.as_bytes(), signature_value.as_bytes()) {
        return Err(AgiError::new("4011900", "Unauthorized [Signature]", 401));
    }

    Ok(repository)
}

/// Validate the callback body: size, JSON content type, and JSON validity.
fn validate_payload(content_type: Option<&str>, raw_body: &str, service_code: &str) -> Result<(), AgiError> {
    if raw_body.len() > MAX_BODY_BYTES {
        return Err(AgiError::new(
            format!("413{service_code}00"),
            "Payload Too Large",
            413,
        ));
    }

    let is_json = content_type
        .map(|value| {
            let mime = value.split(';').next().unwrap_or_default().trim().to_ascii_lowercase();
            mime.contains("/json") || mime.ends_with("+json")
        })
        .unwrap_or(false);
    if !is_json || serde_json::from_str::<serde_json::Value>(raw_body).is_err() {
        return Err(AgiError::new(
            format!("400{service_code}01"),
            "Invalid Field Format [body]",
            400,
        ));
    }

    Ok(())
}

/// Map AGI's transaction status to the application's order status.
pub fn map_callback_status(status_code: &str) -> Option<OrderStatus> {
    match status_code {
        "00" => Some(OrderStatus::Success),
        "05" | "06" => Some(OrderStatus::Failed),
        "01" | "02" | "03" => Some(OrderStatus::Pending),
        _ => None,
    }
}

/// Whether a callback would not change anything meaningful.
pub fn should_ignore_status_transition(previous: Option<OrderStatus>, next: Option<OrderStatus>) -> bool {
    crate::jobs::process_agi_callback::should_ignore_status_transition(previous, next)
}

/// Format an amount as AGI does: no leading zeros, exactly two decimals.
fn format_amount(value: Option<&serde_json::Value>) -> String {
    let raw = match value {
        Some(serde_json::Value::String(text)) => text.clone(),
        Some(serde_json::Value::Number(number)) => number.to_string(),
        _ => String::new(),
    };

    let trimmed = raw.trim_start_matches('+');
    let mut parts = trimmed.splitn(2, '.');
    let whole = parts.next().unwrap_or_default().trim_start_matches('0');
    let fraction = parts.next().unwrap_or_default();

    format!(
        "{}.{:0<2}",
        if whole.is_empty() { "0" } else { whole },
        fraction
    )
}

/// Read a mandatory header, or fail with AGI's `400{service}02`.
fn required_header(request: &Request, header: &str, service_code: &str) -> Result<String, AgiError> {
    let value = request.header(header).unwrap_or_default().trim().to_owned();
    if value.is_empty() {
        return Err(AgiError::new(
            format!("400{service_code}02"),
            format!("Invalid Mandatory Field [{header}]"),
            400,
        ));
    }

    let max_length = match header {
        "X-TIMESTAMP" => 35,
        "X-SIGNATURE" => 2048,
        "X-EXTERNAL-ID" => 64,
        "CHANNEL-ID" => 32,
        _ => 128,
    };
    if value.len() > max_length {
        return Err(AgiError::new(
            format!("400{service_code}01"),
            format!("Invalid Field Format [{header}]"),
            400,
        ));
    }

    Ok(value)
}

/// `X-TIMESTAMP` must be an ISO-8601 instant within the tolerance window.
fn validate_timestamp(timestamp: &str, service_code: &str) -> Result<(), AgiError> {
    // AGI sends ISO-8601 offsets with or without a colon (`+07:00` / `+0700`).
    let normalized = normalize_offset(timestamp);
    let parsed = jiff::Timestamp::strptime("%Y-%m-%dT%H:%M:%S%.f%:z", &normalized)
        .or_else(|_| normalized.parse::<jiff::Timestamp>());

    let Ok(parsed) = parsed else {
        return Err(AgiError::new(
            format!("400{service_code}01"),
            "Invalid Field Format [X-TIMESTAMP]",
            400,
        ));
    };

    let now: jiff::Timestamp = laravel::now().into();
    let skew = (now.as_second() - parsed.as_second()).abs();
    if skew > TIMESTAMP_TOLERANCE_SECONDS {
        return Err(AgiError::new(
            format!("401{service_code}00"),
            "Unauthorized [Timestamp expired]",
            401,
        ));
    }

    Ok(())
}

/// Turn a trailing `+0700` offset into `+07:00`, leaving other forms alone.
fn normalize_offset(timestamp: &str) -> String {
    let bytes = timestamp.as_bytes();
    if bytes.len() >= 5 {
        let offset = &timestamp[timestamp.len() - 5..];
        let sign = offset.starts_with('+') || offset.starts_with('-');
        let digits = offset[1..].chars().all(|character| character.is_ascii_digit());
        let colonless = !offset.contains(':');
        if sign && digits && colonless {
            let head = &timestamp[..timestamp.len() - 5];

            return format!("{head}{}:{}", &offset[..3], &offset[3..]);
        }
    }

    timestamp.to_owned()
}

/// `numeric|decimal:0,2|gt:0|max:9999999999999.99` matching `BankAgiController`.
fn is_valid_amount_value(value: &serde_json::Value) -> bool {
    let text = match value {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Number(n) => n.to_string(),
        _ => return false,
    };
    let trimmed = text.trim();
    if trimmed.is_empty() || trimmed.contains(['e', 'E', '-', '+']) {
        return false;
    }
    let (whole, frac) = match trimmed.split_once('.') {
        Some((w, f)) => (w, f),
        None => (trimmed, ""),
    };
    if whole.is_empty()
        || !whole.chars().all(|c| c.is_ascii_digit())
        || !frac.chars().all(|c| c.is_ascii_digit())
        || frac.len() > 2
    {
        return false;
    }
    match trimmed.parse::<f64>() {
        Ok(n) => n > 0.0 && n <= 9_999_999_999_999.99,
        Err(_) => false,
    }
}

/// `[a-zA-Z0-9_-]{1,max}`.
fn valid_required(value: &str, max: usize) -> bool {
    !value.is_empty()
        && value.len() <= max
        && value
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '_' || character == '-')
}

fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    use subtle::ConstantTimeEq as _;

    left.ct_eq(right).into()
}

/// Unused marker keeping the Base64 import meaningful for future SNAP decoders.
#[allow(dead_code)]
fn _base64_marker() -> base64::engine::general_purpose::GeneralPurpose {
    base64::engine::general_purpose::STANDARD
}
