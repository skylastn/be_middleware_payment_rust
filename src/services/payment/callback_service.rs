//! Merchant callback delivery (`SendMerchantCallback` + `RequestHelper::sendCallback`).
//!
//! The callback POSTs to the project's URL with the project token in the
//! `Token` header. It is dispatched after the transaction commits, with the
//! same retry policy as the PHP job (5 tries, 10 second backoff).

use laravel::http::client;
use laravel::time::ToSpan;

use crate::models::Project;
use crate::support::LogHelper;

pub struct CallbackService;

impl CallbackService {
    /// Send one callback to the merchant.
    ///
    /// A null `paymentCode` is sent as an empty string, as the PHP job does.
    pub async fn send_callback(
        token: &str,
        params: &mut serde_json::Value,
        url: &str,
    ) -> laravel::Result<serde_json::Value> {
        if let Some(object) = params.as_object_mut()
            && object.get("paymentCode").is_some_and(serde_json::Value::is_null)
        {
            object.insert("paymentCode".into(), serde_json::Value::String(String::new()));
        }

        tracing::info!(
            url,
            payload = %LogHelper::redact_sensitive_data(params),
            "Sending Callback"
        );

        let response = client::post(url)
            .timeout(30.seconds())
            .header("Token", token)
            .header("Content-Type", "application/json")
            .json(params.clone())
            .send()
            .await
            .map_err(|error| laravel::Error::msg(format!("Callback to {url} failed: {error}")))?;

        let status = response.status();
        let body = response.text().to_string();

        if !status.is_success() {
            tracing::error!(url, %status, response = %body, "Callback failed");

            return Err(laravel::Error::msg(format!(
                "Callback to {url} failed with status {status}: {body}"
            )));
        }

        tracing::info!(response = %body, "Result Callback");

        Ok(serde_json::from_str(&body).unwrap_or(serde_json::Value::Null))
    }

    /// Find the merchant project that owns an order reference.
    ///
    /// The reference starts with the project type, such as `SPN` in
    /// `SPN-INV-1`, as the PHP callbacks do with `explode('-', $reference)[0]`.
    pub async fn project_for_reference(reference: &str) -> laravel::Result<Option<Project>> {
        let project_type = reference.split('-').next().unwrap_or_default();

        Project::query()
            .filter(Project::r#type.eq(project_type))
            .first()
            .await
    }
}
