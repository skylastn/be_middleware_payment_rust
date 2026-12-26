use app::config::services::{Services, services};
use laravel::config::Env;

#[test]
fn defaults_match_php_config() {
    let cfg = Services::default();

    assert_eq!(cfg.server_port, 2000);
    assert!(!cfg.default_sandbox);
    assert_eq!(cfg.backoffice_token_ttl_minutes, 2880);
    assert_eq!(cfg.admin_otp_ttl_minutes, 10);
    assert_eq!(cfg.admin_otp_resend_cooldown_seconds, 60);
    assert_eq!(cfg.admin_otp_max_per_day, 3);
    assert_eq!(cfg.admin_otp_max_attempts, 5);
    assert!(!cfg.otp_expose_code);
    assert_eq!(
        cfg.bank_agi_allowed_hosts(),
        vec!["bagiapisandbox.ag.co.id"]
    );
    assert_eq!(cfg.trusted_proxies(), vec!["*"]);
}

#[test]
fn parses_env_overrides_and_normalizes_bank_agi_hosts() {
    let env = Env::from_iter([
        ("SERVER_PORT", "2010"),
        ("IS_DEFAULT_SANDBOX", "true"),
        ("ADMIN_OTP_MAX_ATTEMPTS", "3"),
        ("REDIS_PREFIX", "custom_prefix_"),
        (
            "BANK_AGI_ALLOWED_HOSTS",
            " API.AG.CO.ID , , bagiapisandbox.ag.co.id ",
        ),
        ("TRUSTED_PROXIES", " 10.0.0.0/8 , , 172.16.0.0/12 "),
    ]);

    let cfg = services(&env);

    assert_eq!(cfg.server_port, 2010);
    assert!(cfg.default_sandbox);
    assert_eq!(cfg.admin_otp_max_attempts, 3);
    assert_eq!(cfg.redis_prefix.as_deref(), Some("custom_prefix_"));
    assert_eq!(
        cfg.bank_agi_allowed_hosts(),
        vec!["api.ag.co.id", "bagiapisandbox.ag.co.id"]
    );
    assert_eq!(cfg.trusted_proxies(), vec!["10.0.0.0/8", "172.16.0.0/12"]);
}

#[test]
fn trusted_proxies_none_and_false_disable_proxy_trust() {
    let none = services(&Env::from_iter([("TRUSTED_PROXIES", "none")]));
    assert!(none.trusted_proxies().is_empty());

    let disabled = services(&Env::from_iter([("TRUSTED_PROXIES", "FALSE")]));
    assert!(disabled.trusted_proxies().is_empty());
}

#[test]
fn trusted_hosts_allows_app_url_and_loopback_and_honors_override() {
    let defaults = Services::default();
    assert_eq!(
        defaults.trusted_hosts("https://payment.example.com"),
        vec![
            "payment.example.com",
            "*.payment.example.com",
            "127.0.0.1",
            "localhost",
        ]
    );
    assert_eq!(
        defaults.trusted_hosts("http://10.0.0.5:8000"),
        vec!["10.0.0.5", "127.0.0.1", "localhost"]
    );

    let custom = services(&Env::from_iter([(
        "TRUSTED_HOSTS",
        " api.example.com , 127.0.0.1 ",
    )]));
    assert_eq!(
        custom.trusted_hosts("https://payment.example.com"),
        vec!["api.example.com", "127.0.0.1"]
    );
}
