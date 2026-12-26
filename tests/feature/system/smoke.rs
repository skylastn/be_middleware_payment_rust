//! Phase 0 smoke tests: the application boots, serves the API, and reads its config.

use app::config::services::Services;
use laravel::testing::prelude::*;

#[laravel::test]
async fn version_endpoint_reports_the_framework(app: Application) {
    app.get("/api/version").await.assert_ok().assert_see("middleware-payment");
}

#[laravel::test]
async fn health_route_is_registered(app: Application) {
    app.get("/up").await.assert_ok();
}

#[laravel::test]
async fn services_section_reads_the_environment(app: Application) {
    // The section is registered and readable from the application's config.
    let services = app.config().section::<Services>();

    assert_eq!(services.admin_otp_max_attempts, 5);
    assert_eq!(services.backoffice_token_ttl_minutes, 2880);
}

#[test]
fn services_section_defaults_match_the_php_config() {
    let services = Services::default();

    assert_eq!(services.server_port, 2000);
    assert_eq!(services.admin_otp_ttl_minutes, 10);
    assert_eq!(services.admin_otp_resend_cooldown_seconds, 60);
    assert_eq!(services.admin_otp_max_per_day, 3);
    assert!(!services.default_sandbox);
}

#[tokio::test]
async fn smtp_default_mailer_boots_and_sends_over_plain_smtp() {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();

    let server = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let (read_half, mut write_half) = stream.into_split();
        let mut lines = BufReader::new(read_half).lines();
        let mut transcript = Vec::new();
        let mut in_data = false;

        write_half.write_all(b"220 localhost ESMTP test\r\n").await.unwrap();
        while let Ok(Some(line)) = lines.next_line().await {
            if in_data {
                if line == "." {
                    write_half.write_all(b"250 2.0.0 OK queued\r\n").await.unwrap();
                    break;
                } else {
                    transcript.push(line);
                }
                continue;
            }
            transcript.push(line.clone());
            let upper = line.to_ascii_uppercase();
            if upper.starts_with("EHLO") || upper.starts_with("HELO") {
                write_half.write_all(b"250-localhost\r\n250 8BITMIME\r\n").await.unwrap();
            } else if upper.starts_with("MAIL FROM") || upper.starts_with("RCPT TO") {
                write_half.write_all(b"250 OK\r\n").await.unwrap();
            } else if upper == "DATA" {
                in_data = true;
                write_half.write_all(b"354 End data with <CR><LF>.<CR><LF>\r\n").await.unwrap();
            } else if upper == "QUIT" {
                write_half.write_all(b"221 Bye\r\n").await.unwrap();
                break;
            } else {
                write_half.write_all(b"250 OK\r\n").await.unwrap();
            }
        }
        transcript
    });

    let port_str = port.to_string();
    let application = app::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("MAIL_MAILER", "smtp")
        .with_env("MAIL_HOST", "127.0.0.1")
        .with_env("MAIL_PORT", &port_str)
        .with_env("MAIL_SCHEME", "none")
        .create();

    assert_eq!(application.config().mail.default, "smtp");
    assert!(application.config().mail.mailers.contains_key("smtp"));

    let message = laravel::mail::Message::new()
        .subject("OTP Test")
        .cc("cc@example.com")
        .bcc("bcc@example.com")
        .text("Your code is 123456");

    let sent = application
        .scope(async move || {
            laravel::mail::to("user@example.com")
                .send(message)
                .await
        })
        .await
        .expect("smtp send should succeed");

    assert!(sent.id().is_some());

    let transcript = server.await.unwrap();
    assert!(transcript.iter().any(|l| l.contains("RCPT TO:<user@example.com>")));
    assert!(transcript.iter().any(|l| l.contains("RCPT TO:<cc@example.com>")));
    assert!(transcript.iter().any(|l| l.contains("RCPT TO:<bcc@example.com>")));
    assert!(transcript.iter().any(|l| l.contains("Subject: OTP Test")));
    assert!(transcript.iter().any(|l| l.contains("Your code is 123456")));
    assert!(!transcript.iter().any(|l| l.to_ascii_lowercase().starts_with("bcc:")));
}

#[tokio::test]
async fn production_trust_hosts_allows_loopback_health_checks_and_blocks_foreign_hosts() {
    let app = app::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("APP_ENV", "production")
        .with_env("APP_URL", "https://payment.example.com")
        .with_env("MAIL_MAILER", "log")
        .create();

    app.get("/api/version")
        .header("host", "127.0.0.1:2011")
        .await
        .assert_ok();
    app.get("/up")
        .header("host", "localhost:8000")
        .await
        .assert_ok();
    app.get("/api/version")
        .header("host", "payment.example.com")
        .await
        .assert_ok();
    app.get("/api/version")
        .header("host", "evil.example.com")
        .await
        .assert_status(400);
}
