//! SMTP mailer settings (`config/mail.php` `mailers.smtp`).

use std::fmt;
use std::time::Duration;

use laravel::config::mail::MailerConfig;
use laravel::config::{Config, Env};

/// How the SMTP transport negotiates TLS.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SmtpTlsMode {
    /// Implicit TLS from connection start (SMTPS, typically port 465).
    Wrapper,
    /// Plain TCP upgraded with mandatory `STARTTLS` (typically port 587).
    Required,
    /// Plaintext SMTP without TLS (for trusted local relays such as Mailpit/MailHog).
    None,
}

/// Settings for the PHP-compatible `smtp` mailer.
#[derive(Clone, PartialEq, Eq)]
pub struct SmtpSettings {
    pub host: String,
    pub port: u16,
    pub username: Option<String>,
    pub password: Option<String>,
    pub scheme: Option<String>,
    pub timeout: Duration,
}

impl fmt::Debug for SmtpSettings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SmtpSettings")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("username", &self.username)
            .field("password", &self.password.as_ref().map(|_| "[redacted]"))
            .field("scheme", &self.scheme)
            .field("timeout", &self.timeout)
            .finish()
    }
}

impl SmtpSettings {
    /// Read SMTP settings from the same `MAIL_*` environment variables as Laravel PHP.
    pub fn from_env(env: &Env) -> Self {
        let host = env_non_null(env, "MAIL_HOST", true).unwrap_or_else(|| String::from("127.0.0.1"));
        let port = env.get::<u16>("MAIL_PORT").unwrap_or(587);
        let username = env_non_null(env, "MAIL_USERNAME", false);
        let password = env_non_null(env, "MAIL_PASSWORD", false);
        let scheme = env_non_null(env, "MAIL_SCHEME", true)
            .or_else(|| env_non_null(env, "MAIL_ENCRYPTION", true))
            .map(|value| value.to_ascii_lowercase());
        let timeout = Duration::from_secs(env.get::<u64>("MAIL_TIMEOUT").unwrap_or(30));

        Self {
            host,
            port,
            username,
            password,
            scheme,
            timeout,
        }
    }

    /// Resolve the TLS negotiation mode from `MAIL_SCHEME` / `MAIL_ENCRYPTION`, falling back to
    /// the conventional default for the configured port.
    #[must_use]
    pub fn tls_mode(&self) -> SmtpTlsMode {
        let normalized = self
            .scheme
            .as_deref()
            .map(|value| value.trim().to_ascii_lowercase());

        match normalized.as_deref() {
            Some("smtps" | "ssl") => SmtpTlsMode::Wrapper,
            Some("tls" | "starttls") => SmtpTlsMode::Required,
            Some("none" | "plain" | "plaintext") => SmtpTlsMode::None,
            _ => match self.port {
                465 => SmtpTlsMode::Wrapper,
                587 => SmtpTlsMode::Required,
                _ => SmtpTlsMode::None,
            },
        }
    }
}

/// Register the PHP-compatible `smtp` mailer so `MAIL_MAILER=smtp` boots and sends mail.
pub fn register(config: &mut Config, env: &Env) {
    let settings = SmtpSettings::from_env(env);
    config
        .mail
        .add_mailer("smtp", MailerConfig::custom("smtp").settings(settings));
}

fn env_non_null(env: &Env, key: &str, trim: bool) -> Option<String> {
    env.get::<String>(key).and_then(|value| {
        let candidate = if trim { value.trim() } else { value.as_str() };
        if candidate.is_empty() || candidate.eq_ignore_ascii_case("null") {
            None
        } else {
            Some(candidate.to_owned())
        }
    })
}
