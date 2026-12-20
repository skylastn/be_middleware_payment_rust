//! Email a backoffice login code (`SendAdminOtpMail`).

use laravel::queue::{Queueable, job};

use crate::services::MailService;

/// Send the one-time code the admin login asked for.
#[derive(Queueable)]
pub struct SendAdminOtpMail {
    pub email: String,
    pub code: String,
    pub ttl_minutes: i64,
}

#[job(tries = 3, backoff = 10.seconds())]
impl SendAdminOtpMail {
    async fn handle(self) -> laravel::Result<()> {
        MailService::send_otp(&self.email, &self.code, self.ttl_minutes).await
    }
}
