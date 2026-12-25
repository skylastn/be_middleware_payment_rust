//! Payout creation (`PayoutService` + `StripePayoutService`).
//!
//! A payout is stored first, submitted to the gateway, and then moved to
//! `processing` or `failed`. The merchant is told the outcome through its
//! callback URL, with the token of the project that asked for the payout.

use crate::enums::{PayoutGateway, PaymentModeType, TransferStatus};
use crate::exceptions::PayoutError;
use crate::models::request::payment::PayoutRequest;
use crate::models::{Payout, PayoutHistory, Project};
use crate::services::PaymentRepositoryService;
use crate::support::OrderIdGenerator;


pub struct PayoutService;

impl PayoutService {
    /// Create a payout and submit it to its gateway.
    pub async fn create(
        project: &Project,
        request: &PayoutRequest,
    ) -> Result<serde_json::Value, PayoutError> {
        create(project, request).await
    }
}

/// Create a payout and submit it to its gateway.
///
/// The PHP controller wraps this in a DB transaction, so a failure (including
/// a gateway error) rolls the payout row and its history back.
pub async fn create(
    project: &Project,
    request: &PayoutRequest,
) -> Result<serde_json::Value, PayoutError> {
    let system_id = OrderIdGenerator::generate().await?;
    let reference = format!("{}-{system_id}", project.r#type);

    let request_payload = serde_json::json!({
        "amount": request.amount,
        "currency": request.currency,
        "gateway": request.gateway.as_str(),
        "mode": request.mode.as_str(),
        "caller_reference": request.caller_reference,
        "callback_url": request.callback_url,
        "callback_token": project.value,
        "bank_details": request.bank_details,
    });

    let connection = laravel::db::default_connection().map_err(PayoutError::from)?;
    let mut failure: Option<PayoutError> = None;

    let written = connection
        .transaction(async |_connection| {
            let payout = laravel::model::create!(Payout {
                id: uuid::Uuid::new_v4().to_string(),
                amount: request
                    .amount
                    .to_string()
                    .parse()
                    .unwrap_or_else(|_| laravel::numeric::Decimal::from(0_i64)),
                currency: request.currency.to_lowercase(),
                gateway: request.gateway,
                status: TransferStatus::Pending.as_str().to_owned(),
                reference: reference.clone(),
                internal_id: request.caller_reference.clone(),
                request: Some(request_payload.to_string()),
                response: None,
                callback: None,
                completed_at: None,
            })
            .await?;

            log_history(&payout, "created", TransferStatus::Pending, "Payout request received.").await?;

            let result = match execute(&payout, &request.bank_details, request.mode).await {
                Ok(result) => result,
                Err(error) => {
                    let mut payout = payout;
                    laravel::model::update!(payout {
                        status: TransferStatus::Failed.as_str().to_owned(),
                        response: Some(serde_json::json!({"error": error.message}).to_string()),
                    })
                    .await?;
                    log_history(&payout, "gateway_failed", TransferStatus::Failed, &error.message).await?;
                    let _ = send_callback(&payout, false, &error.message).await;

                    let message = error.message.clone();
                    failure = Some(error);
                    return Err(laravel::Error::msg(message));
                }
            };

            let mut payout = payout;
            laravel::model::update!(payout {
                status: TransferStatus::Processing.as_str().to_owned(),
                response: Some(result.to_string()),
            })
            .await?;
            log_history(
                &payout,
                "gateway_processing",
                TransferStatus::Processing,
                "Payout submitted to gateway, awaiting confirmation.",
            )
            .await?;

            Ok(serde_json::json!({
                "transfer_id": result.get("transfer_id").cloned().unwrap_or(serde_json::Value::Null),
                "reference": reference,
                "status": "processing",
            }))
        })
        .await;

    written.map_err(|error| failure.unwrap_or_else(|| PayoutError::from(error)))
}

/// Submit the payout to its gateway, as `resolveGateway`.
async fn execute(
    payout: &Payout,
    _bank_details: &serde_json::Value,
    mode: PaymentModeType,
) -> Result<serde_json::Value, PayoutError> {
    match payout.gateway {
        PayoutGateway::Stripe => execute_stripe(payout, mode).await,
        other => Err(PayoutError::with_code(
            format!("Payout gateway not implemented yet: {}", other.as_str()),
            501,
        )),
    }
}

/// `StripePayoutService::execute`: create a Stripe payout for the amount in cents.
async fn execute_stripe(payout: &Payout, mode: PaymentModeType) -> Result<serde_json::Value, PayoutError> {
    let repository = PaymentRepositoryService::resolve("stripe", Some(mode), None)
        .await?
        .ok_or_else(|| PayoutError::new("Stripe Payment Repository Not Found"))?;

    let secret_key = repository.credential_str("stripe_secretkey").unwrap_or_default().to_owned();
    if secret_key.is_empty() {
        return Err(PayoutError::new("Stripe Secret Key Not Configured"));
    }

    let amount_in_cents = (payout.amount.to_f64().unwrap_or(0.0) * 100.0).round() as i64;

    let form = [
        ("amount", amount_in_cents.to_string()),
        ("currency", payout.currency.clone()),
        ("description", format!("Payout {}", payout.reference)),
        ("metadata[reference]", payout.reference.clone()),
    ];

    let response = laravel::http::client::post("https://api.stripe.com/v1/payouts")
        .header("Authorization", format!("Bearer {secret_key}"))
        .header("Accept", "application/json")
        .form(form)
        .send()
        .await
        .map_err(|error| PayoutError::new(format!("Stripe request failed: {error}")))?;

    let decoded: serde_json::Value = serde_json::from_str(&response.text())
        .map_err(|_| PayoutError::new("Stripe returned an invalid response"))?;

    if !response.successful() {
        let raw_message = decoded
            .pointer("/error/message")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("Stripe rejected the payout");
        let message = if raw_message.contains("insufficient funds") || raw_message.contains("balance") {
            String::from("Platform balance is insufficient.")
        } else if raw_message.contains("routing_number") || raw_message.contains("account_number") {
            String::from("Invalid bank account details.")
        } else if raw_message.contains("currency") {
            String::from("Currency not supported.")
        } else {
            format!("Stripe payout failed: {raw_message}")
        };

        return Err(PayoutError::new(message));
    }

    Ok(serde_json::json!({
        "transfer_id": decoded.get("id").cloned(),
        "message": "Stripe payout created.",
        "gateway": "stripe",
        "stripe_response": decoded,
    }))
}

/// Write one payout history row.
async fn log_history(
    payout: &Payout,
    action: &str,
    status: TransferStatus,
    message: &str,
) -> laravel::Result<()> {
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

    Ok(())
}

/// Notify the merchant of a payout outcome, as `sendCallback`.
pub(crate) async fn send_callback(payout: &Payout, success: bool, error_message: &str) -> laravel::Result<()> {
    let request_data: serde_json::Value = payout
        .request
        .as_deref()
        .and_then(|raw| serde_json::from_str(raw).ok())
        .unwrap_or(serde_json::Value::Null);

    let callback_url = request_data
        .get("callback_url")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    if callback_url.is_empty() {
        return Ok(());
    }

    let caller_reference = request_data
        .get("caller_reference")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    let token = request_data
        .get("callback_token")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();

    let params = serde_json::json!({
        "reference": if caller_reference.is_empty() { payout.reference.clone() } else { caller_reference.to_owned() },
        "external_id": payout.reference,
        "result_code": if success { "00" } else { "99" },
        "status": if success { "success" } else { "failed" },
        "message": if success {
            "Payout completed."
        } else if error_message.is_empty() {
            "Payout failed."
        } else {
            error_message
        },
    });

    // The PHP job retries a failed delivery; a direct send would drop it.
    let _ = crate::jobs::SendPayoutCallback {
        token: token.to_owned(),
        params,
        url_callback: callback_url.to_owned(),
    }
    .dispatch()
    .await;

    Ok(())
}
