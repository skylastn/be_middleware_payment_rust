//! SMTP mail transport backed by `lettre`.

use std::sync::Arc;

use laravel::mail::{Email, MailerDefinition, SentMessage, Transport};
use laravel::{Error, Result};
use lettre::address::Envelope;
use lettre::transport::smtp::authentication::Credentials;
use lettre::transport::smtp::client::{Tls, TlsParameters};
use lettre::{Address as LettreAddress, AsyncSmtpTransport, AsyncTransport, Tokio1Executor};

use crate::config::mail::{SmtpSettings, SmtpTlsMode};

/// Sends rendered `laravel::mail::Email` messages over SMTP using `lettre`.
pub struct SmtpTransport {
    mailer: Arc<AsyncSmtpTransport<Tokio1Executor>>,
}

impl SmtpTransport {
    /// Build a pooled async SMTP transport from the configured settings.
    ///
    /// # Errors
    ///
    /// Fails when TLS parameters cannot be constructed for the configured host.
    pub fn new(settings: &SmtpSettings) -> Result<Self> {
        let mut builder = AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(&settings.host)
            .port(settings.port)
            .timeout(Some(settings.timeout));

        let tls = match settings.tls_mode() {
            SmtpTlsMode::Wrapper => {
                let params = TlsParameters::new(settings.host.clone()).map_err(smtp_error)?;
                Tls::Wrapper(params)
            }
            SmtpTlsMode::Required => {
                let params = TlsParameters::new(settings.host.clone()).map_err(smtp_error)?;
                Tls::Required(params)
            }
            SmtpTlsMode::None => Tls::None,
        };
        builder = builder.tls(tls);

        if let (Some(username), Some(password)) = (&settings.username, &settings.password) {
            builder = builder.credentials(Credentials::new(username.clone(), password.clone()));
        }

        Ok(Self {
            mailer: Arc::new(builder.build()),
        })
    }
}

impl Transport for SmtpTransport {
    async fn send(&self, email: &Email) -> Result<SentMessage> {
        let from = email
            .from()
            .email()
            .parse::<LettreAddress>()
            .map_err(|error| Error::new(500, error).context("invalid SMTP sender address"))?;

        let mut recipients =
            Vec::with_capacity(email.to().len() + email.cc().len() + email.bcc().len());
        for address in email.to().iter().chain(email.cc()).chain(email.bcc()) {
            let parsed = address
                .email()
                .parse::<LettreAddress>()
                .map_err(|error| Error::new(500, error).context("invalid SMTP recipient address"))?;
            recipients.push(parsed);
        }

        let envelope = Envelope::new(Some(from), recipients)
            .map_err(|error| Error::new(500, error).context("invalid SMTP envelope"))?;
        let raw = email.to_mime().await?;

        self.mailer.send_raw(&envelope, &raw).await.map_err(smtp_error)?;

        Ok(SentMessage::new(email.id()))
    }
}

fn smtp_error(error: lettre::transport::smtp::Error) -> Error {
    Error::new(500, error).context("SMTP transport error")
}

/// Register the `smtp` custom mail driver with the application.
pub fn register(registrar: &mut laravel::container::Registrar) {
    registrar
        .mail()
        .extend("smtp", |_app, definition: MailerDefinition| async move {
            let settings = definition.settings::<SmtpSettings>()?;
            SmtpTransport::new(settings)
        });
}
