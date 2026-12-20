//! Outgoing mail (`AdminOtpMail`).
//!
//! Mail is sent through Laravel's mailer, configured by `MAIL_*` in the
//! environment. In tests the `log` mailer keeps messages out of any inbox.

use laravel::mail::{self, Mailable, Message};

/// A message built inline, for mail whose body is generated, not a view.
struct InlineMailable {
    message: Message,
}

impl Mailable for InlineMailable {
    fn build(&self) -> laravel::Result<Message> {
        Ok(self.message.clone())
    }
}

pub struct MailService;

impl MailService {
    /// Send the backoffice login code.
    pub async fn send_otp(to: &str, code: &str, ttl_minutes: i64) -> laravel::Result<()> {
        let html = format!(
            "<p>Your backoffice login code is:</p>\
             <p style=\"font-size:24px;letter-spacing:4px;font-weight:bold\">{}</p>\
             <p>This code expires in {} minutes. If you did not request it, ignore this email.</p>",
            html_escape(code),
            ttl_minutes
        );

        let message = mail::Message::new()
            .subject("Your backoffice login code")
            .html(html);

        mail::to(to).send(InlineMailable { message }).await.map(|_| ())
    }
}

/// Escape text for HTML, as Blade's `e()` helper does.
fn html_escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#039;")
}
