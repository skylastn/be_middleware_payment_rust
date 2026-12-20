//! Deliver a payout callback (`SendPayoutCallback`).

use laravel::queue::{Queueable, job};

use crate::services::CallbackService;

/// POST a payout outcome to a merchant, with its project token.
#[derive(Queueable)]
pub struct SendPayoutCallback {
    pub token: String,
    pub params: serde_json::Value,
    pub url_callback: String,
}

#[job(tries = 5, backoff = 10.seconds())]
impl SendPayoutCallback {
    async fn handle(mut self) -> laravel::Result<()> {
        CallbackService::send_callback(&self.token, &mut self.params, &self.url_callback).await?;

        Ok(())
    }
}
