//! Deliver a merchant webhook (`SendMerchantCallback`).

use laravel::queue::{Queueable, job};

use crate::services::CallbackService;

/// POST a callback payload to a merchant, with its project token.
///
/// The PHP job runs 5 tries with a 10 second backoff and throws when the
/// merchant answers a non-2xx status, so the queue retries it.
#[derive(Queueable)]
pub struct SendMerchantCallback {
    pub token: String,
    pub params: serde_json::Value,
    pub url_callback: String,
}

#[job(tries = 5, backoff = 10.seconds())]
impl SendMerchantCallback {
    async fn handle(mut self) -> laravel::Result<()> {
        CallbackService::send_callback(&self.token, &mut self.params, &self.url_callback).await?;

        Ok(())
    }
}
