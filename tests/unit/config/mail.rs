use std::time::Duration;

use app::config::mail::{SmtpSettings, SmtpTlsMode};
use laravel::config::Env;

#[test]
fn reads_mail_env_and_redacts_password_in_debug() {
    let env = Env::from_iter([
        ("MAIL_HOST", "smtp.gmail.com"),
        ("MAIL_PORT", "465"),
        ("MAIL_SCHEME", "smtps"),
        ("MAIL_USERNAME", "mailer@example.com"),
        ("MAIL_PASSWORD", "super-secret-app-password"),
        ("MAIL_TIMEOUT", "15"),
    ]);

    let settings = SmtpSettings::from_env(&env);

    assert_eq!(settings.host, "smtp.gmail.com");
    assert_eq!(settings.port, 465);
    assert_eq!(settings.username.as_deref(), Some("mailer@example.com"));
    assert_eq!(settings.password.as_deref(), Some("super-secret-app-password"));
    assert_eq!(settings.scheme.as_deref(), Some("smtps"));
    assert_eq!(settings.timeout, Duration::from_secs(15));
    assert_eq!(settings.tls_mode(), SmtpTlsMode::Wrapper);

    let debug = format!("{settings:?}");
    assert!(!debug.contains("super-secret-app-password"));
    assert!(debug.contains("[redacted]"));
}

#[test]
fn treats_empty_and_null_env_values_as_unset_and_falls_back_to_encryption() {
    let env = Env::from_iter([
        ("MAIL_HOST", "  "),
        ("MAIL_USERNAME", "null"),
        ("MAIL_PASSWORD", ""),
        ("MAIL_SCHEME", "null"),
        ("MAIL_ENCRYPTION", "TLS"),
    ]);

    let settings = SmtpSettings::from_env(&env);

    assert_eq!(settings.host, "127.0.0.1");
    assert_eq!(settings.port, 587);
    assert_eq!(settings.username, None);
    assert_eq!(settings.password, None);
    assert_eq!(settings.scheme.as_deref(), Some("tls"));
    assert_eq!(settings.timeout, Duration::from_secs(30));
    assert_eq!(settings.tls_mode(), SmtpTlsMode::Required);
}

#[test]
fn resolves_tls_mode_from_scheme_and_port_defaults() {
    let make = |scheme: Option<&str>, port: u16| SmtpSettings {
        host: String::from("smtp.example.com"),
        port,
        username: None,
        password: None,
        scheme: scheme.map(str::to_owned),
        timeout: Duration::from_secs(30),
    };

    assert_eq!(make(Some("smtps"), 587).tls_mode(), SmtpTlsMode::Wrapper);
    assert_eq!(make(Some("SSL"), 2525).tls_mode(), SmtpTlsMode::Wrapper);
    assert_eq!(make(Some("tls"), 2525).tls_mode(), SmtpTlsMode::Required);
    assert_eq!(make(Some("starttls"), 25).tls_mode(), SmtpTlsMode::Required);
    assert_eq!(make(Some("none"), 465).tls_mode(), SmtpTlsMode::None);
    assert_eq!(make(Some("plain"), 587).tls_mode(), SmtpTlsMode::None);
    assert_eq!(make(Some("smtp"), 465).tls_mode(), SmtpTlsMode::Wrapper);
    assert_eq!(make(Some("smtp"), 587).tls_mode(), SmtpTlsMode::Required);
    assert_eq!(make(Some("smtp"), 1025).tls_mode(), SmtpTlsMode::None);
    assert_eq!(make(None, 465).tls_mode(), SmtpTlsMode::Wrapper);
    assert_eq!(make(None, 587).tls_mode(), SmtpTlsMode::Required);
    assert_eq!(make(None, 25).tls_mode(), SmtpTlsMode::None);
}
