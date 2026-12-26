//! Internal operator endpoints (`OtherController`, `TestController`).
//!
//! These are admin-only diagnostics: they sign a Duitku payload, pull Duitku's
//! fee list into payment methods, and dispatch a queue job on demand.

use laravel::http::{Request, Response};
use laravel::prelude::*;
use sha2::{Digest, Sha256};

use crate::models::{PaymentGateway, PaymentMethod};
use crate::support::ApiResponse;

/// `POST /api/other/duitkuEncrpyt`
///
/// Only exists while `APP_DEBUG` is on, as the PHP service requires.
pub async fn duitku_encrypt(request: Request) -> Response {
    if !laravel::config().app.debug {
        return failed("Apps on Production Mode");
    }

    let payload: serde_json::Value = request.json().unwrap_or(serde_json::Value::Null);
    let field = |name: &str| {
        payload
            .get(name)
            .map(|value| match value {
                serde_json::Value::String(text) => text.clone(),
                other => other.to_string(),
            })
            .unwrap_or_default()
    };

    let date_now = laravel::now().strftime("%Y-%m-%d %H:%M:%S").to_string();
    let merchant_code = field("merchantCode");
    let payment_amount = field("paymentAmount");
    let api_key = field("apiKey");

    let signature = if field("type") == "callback" {
        let merchant_order_id = field("merchantOrderId");
        sha256_hex(&format!("{merchant_code}{payment_amount}{merchant_order_id}{api_key}"))
    } else {
        sha256_hex(&format!("{merchant_code}{payment_amount}{date_now}{api_key}"))
    };

    ApiResponse::success(
        serde_json::json!({
            "date": date_now,
            "request": payload,
            "signature": signature,
        }),
        "Success Create DuitkuEncrpyt",
        200,
    )
    .into_response()
}

/// `GET /api/other/duitkuPaymentSync`
///
/// Asks Duitku for its fee list and creates a payment method for every listed
/// method that the database does not have yet.
pub async fn duitku_payment_sync(request: Request) -> Response {
    let repository_id = query(&request, "paymentRepositoryId").unwrap_or_default();
    let Some(repository) = crate::models::PaymentRepository::find(repository_id).await.ok().flatten() else {
        return failed("Payment Repository Not Found");
    };

    let merchant_code = repository.credential_str("duitku_merchantcode").unwrap_or_default().to_owned();
    let merchant_key = repository.credential_str("duitku_merchantkey").unwrap_or_default().to_owned();
    let base_url = repository
        .credential_str("duitku_baseurl")
        .map(str::to_owned)
        .unwrap_or_else(|| String::from("https://sandbox.duitku.com"));

    // Duitku signs the fee inquiry with SHA-256 of merchant code, amount, and key.
    let payment_amount = "10000";
    let signature = sha256_hex(&format!("{merchant_code}{payment_amount}{merchant_key}"));

    let response = laravel::http::client::post(format!("{base_url}/webapi/api/merchant/paymentmethod/getpaymentmethod"))
        .json(serde_json::json!({
            "merchantcode": merchant_code,
            "amount": payment_amount,
            "signature": signature,
            "datetime": laravel::now().strftime("%Y-%m-%d %H:%M:%S").to_string(),
        }))
        .send()
        .await;

    let decoded: serde_json::Value = match response {
        Ok(response) => serde_json::from_str(&response.text()).unwrap_or(serde_json::Value::Null),
        Err(error) => {
            tracing::error!(%error, "Duitku payment sync HTTP request failed");
            return failed(&format!("Duitku request failed: {error}"));
        }
    };

    let gateway_id = match PaymentGateway::query()
        .filter(PaymentGateway::key.eq("duitku"))
        .filter(PaymentGateway::deleted_at.is_null())
        .order_by(PaymentGateway::id.desc())
        .first()
        .await
    {
        Ok(Some(gateway)) => Some(gateway.id),
        _ => None,
    };

    let existing: Vec<String> = PaymentMethod::query()
        .filter(PaymentMethod::payment_gateway_id.is_in(gateway_id.clone().into_iter().collect::<Vec<_>>()))
        .get()
        .await
        .unwrap_or_default()
        .into_iter()
        .map(|method| method.key)
        .collect();

    let fees = decoded
        .get("paymentFee")
        .and_then(serde_json::Value::as_array)
        .cloned()
        .unwrap_or_default();

    // The PHP controller wraps the sync in a DB transaction: a failure partway
    // through rolls back the methods already created.
    let connection = match laravel::db::default_connection() {
        Ok(connection) => connection,
        Err(error) => {
            tracing::error!(%error, "Failed to get DB connection for Duitku payment sync");
            return failed(&error.to_string());
        }
    };
    let created = connection
        .transaction(async |_connection| {
            let mut created = Vec::new();
            for fee in &fees {
                let key = fee.get("paymentMethod").and_then(serde_json::Value::as_str).unwrap_or_default();
                if key.is_empty() || existing.contains(&key.to_owned()) {
                    continue;
                }

                let method = PaymentMethod::query()
                    .create()
                    .key(key)
                    .name(fee.get("paymentName").and_then(serde_json::Value::as_str).unwrap_or(key))
                    .payment_gateway_id(gateway_id.clone())
                    .await?;
                created.push(method);
            }

            Ok::<_, laravel::Error>(created)
        })
        .await;
    let created = match created {
        Ok(created) => created,
        Err(error) => {
            tracing::error!(%error, "Failed to save synced Duitku payment methods");
            return failed(&error.to_string());
        }
    };

    // The cache is invalidated so the new methods appear at once.
    crate::services::PaymentDiscoveryService::invalidate_method_cache().await;

    ApiResponse::success(
        serde_json::json!(created
            .iter()
            .map(|method| serde_json::json!({"id": method.id, "key": method.key, "name": method.name}))
            .collect::<Vec<_>>()),
        "Success Sync Duitku",
        200,
    )
    .into_response()
}

/// `GET|POST /api/test/queue`
pub async fn test_queue(request: Request) -> Response {
    let payload: serde_json::Value = request.json().unwrap_or(serde_json::Value::Null);
    let message = payload
        .get("message")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned)
        .unwrap_or_else(|| format!("Test queue job from endpoint at {}", laravel::now()));

    let job = crate::jobs::TestQueueJob {
        message: message.clone(),
    };

    // PHP's `$request->boolean('after_commit')` dispatches inside a DB
    // transaction with ->afterCommit(), so the job is pushed only when the
    // transaction commits.
    let after_commit = [payload.get("after_commit").and_then(serde_json::Value::as_bool), query(&request, "after_commit").map(|value| truthy(&value))]
        .into_iter()
        .flatten()
        .next()
        .unwrap_or(false);

    let dispatched = if after_commit {
        match laravel::db::default_connection() {
            Ok(connection) => connection
                .transaction(async |_connection| job.dispatch().await.map(drop))
                .await,
            Err(error) => Err(error),
        }
    } else {
        job.dispatch().await.map(drop)
    };
    let note = if after_commit {
        "dispatched with afterCommit() inside transaction"
    } else {
        "dispatched normally"
    };

    match dispatched {
        Ok(()) => ApiResponse::success(
            serde_json::json!({
                "dispatched": true,
                "note": note,
                "message": message,
                "queue_connection": laravel::config().queue.default,
            }),
            "Test job dispatched to queue. Check Telescope or logs to confirm it was processed.",
            200,
        )
        .into_response(),
        Err(error) => {
            tracing::error!(%error, "Failed to dispatch test queue job");
            failed_with_code(&error.to_string(), "Failed to dispatch test job", 500)
        }
    }
}

/// PHP's `$request->boolean()` truthiness: true, "1", "on", "yes", "true".
fn truthy(value: &str) -> bool {
    matches!(value.to_ascii_lowercase().as_str(), "1" | "true" | "on" | "yes")
}

/// Lowercase hex SHA-256, as PHP's `hash('sha256', ...)`.
fn sha256_hex(value: &str) -> String {
    hex::encode(Sha256::digest(value.as_bytes()))
}

fn failed(message: &str) -> Response {
    ApiResponse::failed_simple(serde_json::json!(message), message, 400).into_response()
}

fn failed_with_code(message: &str, title: &str, code: u16) -> Response {
    ApiResponse::failed_simple(serde_json::json!(message), title, code).into_response()
}

fn query(request: &Request, name: &str) -> Option<String> {
    let query = request.uri().query()?;

    url::form_urlencoded::parse(query.as_bytes())
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.into_owned())
}
