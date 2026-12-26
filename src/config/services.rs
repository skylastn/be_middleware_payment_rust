//! The application's own settings, read from the environment.

use laravel::config::{Env, Section};

/// Settings the payment middleware reads from the environment.
///
/// These mirror the values the PHP app reads through `config('payment.*')` and
/// `config('backoffice.*')`.
#[derive(Debug, Clone, Section)]
pub struct Services {
    /// Public URL of the hosted payment page.
    #[env("PAYMENT_URL")]
    pub payment_url: Option<String>,
    /// Base URL of the socket notification service.
    #[env("SOCKET_API_URL")]
    pub socket_api_url: Option<String>,
    /// Port the HTTP server listens on.
    #[env("SERVER_PORT", default = 2000)]
    pub server_port: u16,
    /// Whether sandbox is the default gateway mode.
    #[env("IS_DEFAULT_SANDBOX", default = false)]
    pub default_sandbox: bool,
    /// Backoffice token lifetime in minutes.
    #[env("BACKOFFICE_TOKEN_TTL_MINUTES", default = 2880)]
    pub backoffice_token_ttl_minutes: u64,
    /// Admin OTP lifetime in minutes.
    #[env("ADMIN_OTP_TTL_MINUTES", default = 10)]
    pub admin_otp_ttl_minutes: u64,
    /// Seconds before another OTP may be requested.
    #[env("ADMIN_OTP_RESEND_COOLDOWN_SECONDS", default = 60)]
    pub admin_otp_resend_cooldown_seconds: u64,
    /// Codes that may be issued per email per day.
    #[env("ADMIN_OTP_MAX_PER_DAY", default = 3)]
    pub admin_otp_max_per_day: u64,
    /// Wrong-code attempts allowed per OTP.
    #[env("ADMIN_OTP_MAX_ATTEMPTS", default = 5)]
    pub admin_otp_max_attempts: u64,
    /// Hosts the Bank AGI base URL may point at, comma separated.
    #[env("BANK_AGI_ALLOWED_HOSTS", default = "bagiapisandbox.ag.co.id")]
    pub bank_agi_allowed_hosts_raw: String,
    /// The application encryption key, used for deterministic ids such as
    /// Paprika's `X-EXTERNAL-ID`.
    #[env("APP_KEY")]
    pub app_key: Option<String>,
    /// Whether the OTP is returned in the response (local/testing only).
    #[env("ADMIN_OTP_EXPOSE_CODE", default = false)]
    pub otp_expose_code: bool,
    /// Explicit Redis key prefix (`REDIS_PREFIX`), as Laravel's `database.php`
    /// reads it. When unset, the prefix is derived from `APP_NAME`.
    #[env("REDIS_PREFIX")]
    pub redis_prefix: Option<String>,
    /// Comma-separated reverse proxy IPs, CIDRs, `*`, or `none`
    /// (`TRUSTED_PROXIES`, matching PHP's `config/trustedproxy.php`).
    #[env("TRUSTED_PROXIES", default = "*")]
    pub trusted_proxies_raw: String,
    /// Optional comma-separated list of trusted `Host` header patterns
    /// (`TRUSTED_HOSTS`). When unset, trusts the `APP_URL` host, its subdomains,
    /// `127.0.0.1`, and `localhost` (so container health checks work in production).
    #[env("TRUSTED_HOSTS")]
    pub trusted_hosts_raw: Option<String>,
}

impl Services {
    /// The allowed Bank AGI hosts, split from the comma separated setting.
    pub fn bank_agi_allowed_hosts(&self) -> Vec<String> {
        self.bank_agi_allowed_hosts_raw
            .split(',')
            .map(|host| host.trim().to_lowercase())
            .filter(|host| !host.is_empty())
            .collect()
    }

    /// Trusted proxy addresses/CIDRs for `X-Forwarded-*` headers.
    /// `none` / `false` returns an empty list (trust no proxies).
    pub fn trusted_proxies(&self) -> Vec<String> {
        let trimmed = self.trusted_proxies_raw.trim();
        if trimmed.eq_ignore_ascii_case("none") || trimmed.eq_ignore_ascii_case("false") {
            return Vec::new();
        }

        trimmed
            .split(',')
            .map(str::trim)
            .filter(|entry| !entry.is_empty())
            .map(str::to_owned)
            .collect()
    }

    /// Trusted `Host` patterns for `TrustHosts` middleware in non-local envs.
    pub fn trusted_hosts(&self, app_url: &str) -> Vec<String> {
        if let Some(raw) = &self.trusted_hosts_raw {
            let configured: Vec<String> = raw
                .split(',')
                .map(str::trim)
                .filter(|entry| !entry.is_empty())
                .map(str::to_owned)
                .collect();
            if !configured.is_empty() {
                return configured;
            }
        }

        let mut hosts = Vec::new();
        if let Ok(parsed) = url::Url::parse(app_url)
            && let Some(host) = parsed.host_str()
        {
            let lower = host.to_ascii_lowercase();
            hosts.push(lower.clone());
            let is_ip = host.starts_with('[') || host.parse::<std::net::IpAddr>().is_ok();
            if !is_ip && lower != "localhost" {
                hosts.push(format!("*.{lower}"));
            }
        }

        for local in ["127.0.0.1", "localhost"] {
            if !hosts.iter().any(|existing| existing == local) {
                hosts.push(local.to_owned());
            }
        }

        hosts
    }
}

/// Read the section from the environment.
pub fn services(env: &Env) -> Services {
    Services::from_env(env)
}
