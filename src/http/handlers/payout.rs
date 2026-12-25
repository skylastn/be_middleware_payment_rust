//! Payout webhooks (`PayoutService::handleWebhook` + `StripePayoutService`).
//!
//! Stripe signs the raw body with the webhook secret of one of the gateway's
//! repositories. The event's reference identifies the payout, and its type
//! decides whether the payout succeeded.

use laravel::http::{Json, Request, Response};
use laravel::prelude::*;

use crate::enums::TransferStatus;
use crate::models::{Payout, PayoutHistory};
use crate::support::ApiResponse;
use crate::support::signature;

/// What a payout webhook reported.
#[derive(Debug, Clone)]
pub struct PayoutWebhookResult {
    pub reference: String,
    pub success: bool,
    pub gateway_status: String,
}

/// `POST /api/callback/payout/stripe`
pub async fn callback_payout_stripe(request: Request) -> laravel::Result<Response> {
    let raw_body = request
        .content()
        .map(|bytes| String::from_utf8_lossy(bytes).into_owned())
        .unwrap_or_default();
    let payload: serde_json::Value = serde_json::from_str(&raw_body).unwrap_or(serde_json::Value::Null);

    match handle_payout_webhook(&request, &raw_body, &payload).await {
        Ok(_) => Ok(ApiResponse::success(
            serde_json::json!("Success Send Callback"),
            "Success",
            200,
        )
        .into_response()),
        Err(error) => {
            tracing::error!(%error, "Payout webhook rejected");
            let message = error.to_string();

            Ok(ApiResponse::failed_simple(serde_json::json!(message), &message, 400).into_response())
        }
    }
}

/// Verify and apply a Stripe payout webhook.
pub async fn handle_payout_webhook(
    request: &Request,
    raw_body: &str,
    payload: &serde_json::Value,
) -> laravel::Result<Payout> {
    let Some(signature_header) = request.header("Stripe-Signature") else {
        return Err(laravel::Error::msg("Missing Stripe-Signature header"));
    };

    let stripe_gateway_ids: Vec<String> = crate::models::PaymentGateway::query()
        .filter(crate::models::PaymentGateway::key.eq("stripe"))
        .get()
        .await?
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
            .await?
    };

    let now = jiff::Timestamp::now().as_second();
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
        return Err(laravel::Error::msg("Invalid Stripe webhook signature"));
    };

    let result = payout_result(&event)?;

    let Some(payout) = Payout::first_where(Payout::reference.eq(result.reference.as_str())).await? else {
        return Err(laravel::Error::msg(format!("Payout not found: {}", result.reference)));
    };

    let status = if result.success {
        TransferStatus::Success
    } else {
        TransferStatus::Failed
    };
    let action = if result.success { "webhook_success" } else { "webhook_failed" };
    let message = if result.success {
        "Webhook confirmed payout success."
    } else {
        "Webhook reported payout failure."
    };

    let mut payout = payout;
    laravel::model::update!(payout {
        status: status.as_str().to_owned(),
        callback: Some(payload.to_string()),
        completed_at: Some(laravel::now()),
    })
    .await?;

    laravel::model::create!(PayoutHistory {
        id: uuid::Uuid::new_v4().to_string(),
        payout_id: payout.id.clone(),
        action: action.to_owned(),
        status: status.as_str().to_owned(),
        message: Some(message.to_owned()),
        metadata: None,
        performed_at: laravel::now(),
    })
    .await?;

    let _ = crate::services::payment::payout_service::send_callback(
        &payout,
        result.success,
        &result.gateway_status,
    )
    .await;

    Ok(payout)
}

/// Read the reference and outcome from a Stripe payout event.
pub fn payout_result(event: &serde_json::Value) -> laravel::Result<PayoutWebhookResult> {
    let gateway_status = event
        .get("type")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let success = gateway_status == "payout.paid";

    let object = event.pointer("/data/object");
    let reference = object
        .and_then(|object| object.get("reference"))
        .and_then(serde_json::Value::as_str)
        .or_else(|| {
            object
                .and_then(|object| object.pointer("/metadata/reference"))
                .and_then(serde_json::Value::as_str)
        })
        .unwrap_or_default()
        .to_owned();

    if reference.is_empty() {
        return Err(laravel::Error::msg("Reference not found in webhook event"));
    }

    Ok(PayoutWebhookResult {
        reference,
        success,
        gateway_status,
    })
}

/// `POST /api/paprika/snap/v1.0/access-token/b2b`
///
/// Paprika signs `clientKey|timestamp` with its private key; the repository's
/// `public_key_paprika` verifies it, and a valid handshake stores a SNAP token
/// in Redis for 15 minutes.
pub async fn paprika_access_token(request: Request) -> Response {
    let client_key = request.header("X-CLIENT-KEY").unwrap_or_default().trim().to_owned();
    let timestamp = request.header("X-TIMESTAMP").unwrap_or_default().trim().to_owned();
    let signature_value = request.header("X-SIGNATURE").unwrap_or_default().trim().to_owned();

    if client_key.is_empty() || timestamp.is_empty() || signature_value.is_empty() {
        return snap_error(
            "4007302",
            "Missing Mandatory Field [X-CLIENT-KEY, X-TIMESTAMP, or X-SIGNATURE]",
            400,
        );
    }

    // The client key is a UUID or an alphanumeric id.
    if !(8..=128).contains(&client_key.len())
        || !client_key
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '.' || character == '-')
    {
        return snap_error("4017300", "Unauthorized [Invalid Client Key format]", 401);
    }

    let normalized = normalize_snap_timestamp(&timestamp);
    let Ok(parsed) = normalized.parse::<jiff::Timestamp>() else {
        return snap_error("4007301", "Invalid Field Format [X-TIMESTAMP]", 400);
    };
    let now: jiff::Timestamp = laravel::now().into();
    let skew = (now.as_second() - parsed.as_second()).abs();
    if skew > 300 {
        return snap_error("4017300", "Unauthorized [Timestamp expired]", 401);
    }

    let grant_type = request
        .json::<serde_json::Value>()
        .ok()
        .and_then(|body| body.get("grantType").and_then(serde_json::Value::as_str).map(str::to_owned))
        .unwrap_or_default();
    if grant_type != "client_credentials" {
        return snap_error(
            "4007301",
            "Invalid Field Format [grantType must be client_credentials]",
            400,
        );
    }

    let repository = match crate::services::PaymentRepositoryService::by_paprika_client_key(&client_key).await {
        Ok(repository) => repository,
        Err(_) => return snap_error("5007301", "Internal Server Error", 500),
    };
    let Some(repository) = repository else {
        return snap_error("4017300", "Unauthorized [Unknown Client Key]", 401);
    };

    let public_key = repository.credential_str("public_key_paprika").unwrap_or_default();
    if public_key.is_empty() {
        return snap_error("4017300", "Unauthorized [Public key not found for client]", 401);
    }

    let verified = signature::verify_rsa_sha256(
        &format!("{client_key}|{timestamp}"),
        &signature_value,
        public_key,
    )
    .unwrap_or(false);
    if !verified {
        return snap_error("4017300", "Unauthorized [Signature]", 401);
    }

    let expires_in = 900_u64;
    // The generator is not `Send`, so it is scoped before any await.
    let access_token = {
        use rand::RngExt as _;
        let mut rng = rand::rng();
        let bytes: Vec<u8> = (0..32).map(|_| rng.random::<u8>()).collect();
        hex::encode(bytes)
    };
    if crate::services::RedisService::store_snap_access_token(&access_token, &client_key, expires_in)
        .await
        .is_err()
    {
        return snap_error("5007301", "Internal Server Error", 500);
    }

    Json(serde_json::json!({
        "responseCode": "2007300",
        "responseMessage": "Successful",
        "accessToken": access_token,
        "tokenType": "Bearer",
        "expiresIn": expires_in.to_string(),
    }))
    .into_response()
}

/// The SNAP error body, with its HTTP status.
fn snap_error(code: &str, message: &str, status: u16) -> Response {
    let status =
        laravel::http::StatusCode::from_u16(status).unwrap_or(laravel::http::StatusCode::BAD_REQUEST);

    (
        status,
        Json(serde_json::json!({"responseCode": code, "responseMessage": message})),
    )
        .into_response()
}

/// Accept `2026-01-01T00:00:00+0700` as well as the colon form jiff parses.
fn normalize_snap_timestamp(timestamp: &str) -> String {
    let bytes = timestamp.as_bytes();
    if bytes.len() >= 5 {
        let offset = &timestamp[timestamp.len() - 5..];
        let sign = offset.starts_with('+') || offset.starts_with('-');
        let digits = offset[1..].chars().all(|character| character.is_ascii_digit());
        if sign && digits && !offset.contains(':') {
            let head = &timestamp[..timestamp.len() - 5];

            return format!("{head}{}:{}", &offset[..3], &offset[3..]);
        }
    }

    timestamp.to_owned()
}
