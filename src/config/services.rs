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
    /// Google OAuth 2.0 client ID for backoffice sign-in (`GOOGLE_CLIENT_ID`).
    #[env("GOOGLE_CLIENT_ID")]
    pub google_client_id: Option<String>,
    /// Google OAuth 2.0 client secret for backoffice sign-in (`GOOGLE_CLIENT_SECRET`).
    #[env("GOOGLE_CLIENT_SECRET")]
    pub google_client_secret: Option<String>,
    /// Google OAuth 2.0 redirect URI (`GOOGLE_REDIRECT_URI`). Defaults to
    /// `{APP_URL}/api/auth/google/callback` when unset.
    #[env("GOOGLE_REDIRECT_URI")]
    pub google_redirect_uri: Option<String>,
    /// Optional comma-separated list of allowed Google email domains
    /// (`GOOGLE_ALLOWED_DOMAINS`). Empty allows any verified email in `users`.
    #[env("GOOGLE_ALLOWED_DOMAINS")]
    pub google_allowed_domains_raw: Option<String>,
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

    /// True when both Google OAuth client ID and secret are configured.
    pub fn google_enabled(&self) -> bool {
        self.google_client_id.as_deref().is_some_and(|v| !v.trim().is_empty())
            && self.google_client_secret.as_deref().is_some_and(|v| !v.trim().is_empty())
    }

    /// Resolve the Google OAuth callback URL, falling back to `{APP_URL}/api/auth/google/callback`.
    pub fn resolved_google_redirect_uri(&self, app_url: &str) -> String {
        if let Some(uri) = self.google_redirect_uri.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
            return uri.to_owned();
        }
        format!("{}/api/auth/google/callback", app_url.trim_end_matches('/'))
    }

    /// Optional domain allow-list for Google Sign-In emails (lowercased).
    pub fn google_allowed_domains(&self) -> Vec<String> {
        self.google_allowed_domains_raw
            .as_deref()
            .unwrap_or("")
            .split(',')
            .map(|domain| domain.trim().trim_start_matches('@').to_ascii_lowercase())
            .filter(|domain| !domain.is_empty())
            .collect()
    }
}

/// Read the section from the environment.
pub fn services(env: &Env) -> Services {
    Services::from_env(env)
}
