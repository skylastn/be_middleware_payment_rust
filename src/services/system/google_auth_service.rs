//! Google OAuth 2.0 sign-in for backoffice accounts (Authorization Code + PKCE).
//!
//! Only accounts that already exist in `users` with `email_verified = true` and
//! pass `can_access_backoffice()` can complete login. The Sanctum bearer token
//! is never placed in a redirect query string; the callback stores a single-use
//! 60-second exchange code in Redis that the SPA trades via `POST /api/auth/google/exchange`.

use base64::Engine as _;
use chrono::Utc;
use rand::RngExt as _;
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use crate::config::services::Services;
use crate::exceptions::AuthError;
use crate::models::User;
use crate::models::response::auth::LoginResult;
use crate::services::RedisService;
use crate::services::system::token_service::TokenService;
use crate::support::FormatHelper;

const GOOGLE_AUTH_URL: &str = "https://accounts.google.com/o/oauth2/v2/auth";
const GOOGLE_TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
const GOOGLE_TOKENINFO_URL: &str = "https://oauth2.googleapis.com/tokeninfo";

const STATE_PREFIX: &str = "oauth_google_state:";
const EXCHANGE_PREFIX: &str = "oauth_google_exchange:";
const STATE_TTL_SECONDS: u64 = 300;
const EXCHANGE_TTL_SECONDS: u64 = 60;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredOAuthState {
    code_verifier: String,
    created_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredExchangeCode {
    user_id: i64,
    email: String,
}

pub struct GoogleAuthService;

impl GoogleAuthService {
    /// Start Google OAuth by storing PKCE verifier + state in Redis and returning the consent URL.
    pub async fn begin_login(settings: &Services, app_url: &str) -> Result<String, AuthError> {
        let (client_id, _secret) = require_credentials(settings)?;
        let redirect_uri = settings.resolved_google_redirect_uri(app_url);

        let state = random_hex(32);
        let code_verifier = random_url_safe(48);
        let code_challenge = pkce_code_challenge(&code_verifier);
        let state_key = format!("{STATE_PREFIX}{state}");

        RedisService::set_json(
            &state_key,
            &StoredOAuthState {
                code_verifier,
                created_at: Utc::now().timestamp(),
            },
            Some(STATE_TTL_SECONDS),
        )
        .await
        .map_err(|error| AuthError::Validation(format!("Failed to initialize Google login: {error}")))?;

        let domains = settings.google_allowed_domains();
        Ok(build_authorize_url(
            client_id,
            &redirect_uri,
            &state,
            &code_challenge,
            &domains,
        ))
    }

    /// Complete the Google callback, verify claims, check `users`, and return a one-time exchange code.
    pub async fn handle_callback(
        code: &str,
        state: &str,
        settings: &Services,
        app_url: &str,
    ) -> Result<String, AuthError> {
        let (client_id, client_secret) = require_credentials(settings)?;
        let redirect_uri = settings.resolved_google_redirect_uri(app_url);

        let code = code.trim();
        let state = state.trim();
        if code.is_empty() || state.is_empty() || !is_safe_token(state) {
            return Err(AuthError::Validation("Invalid Google login response.".into()));
        }

        let state_key = format!("{STATE_PREFIX}{state}");
        let stored_state: Option<StoredOAuthState> = RedisService::get_json(&state_key)
            .await
            .map_err(|_| AuthError::Validation("Failed to verify Google login session.".into()))?;
        let _ = RedisService::delete(&[state_key.as_str()]).await;

        let Some(stored_state) = stored_state else {
            return Err(AuthError::Validation("Google login session expired or invalid. Please try again.".into()));
        };

        let id_token = exchange_code_for_id_token(
            code,
            client_id,
            client_secret,
            &redirect_uri,
            &stored_state.code_verifier,
        )
        .await?;

        let claims = fetch_tokeninfo(&id_token).await?;
        let allowed_domains = settings.google_allowed_domains();
        let email = validate_google_claims(&claims, client_id, &allowed_domains, Utc::now().timestamp())?;

        let user = User::first_where(User::email.eq(email.as_str()))
            .await
            .map_err(|error| AuthError::Validation(error.to_string()))?;

        let Some(user) = user.filter(User::can_access_backoffice) else {
            return Err(AuthError::Forbidden(
                "This Google account is not authorized to access the backoffice.".into(),
            ));
        };

        let exchange_code = random_hex(32);
        let exchange_key = format!("{EXCHANGE_PREFIX}{exchange_code}");
        RedisService::set_json(
            &exchange_key,
            &StoredExchangeCode {
                user_id: user.id,
                email: user.email,
            },
            Some(EXCHANGE_TTL_SECONDS),
        )
        .await
        .map_err(|_| AuthError::Validation("Failed to finalize Google login.".into()))?;

        Ok(exchange_code)
    }

    /// Consume the single-use exchange code and issue a backoffice Sanctum token.
    pub async fn exchange_login_code(exchange_code: &str, settings: &Services) -> Result<LoginResult, AuthError> {
        let code = exchange_code.trim();
        if code.is_empty() || !is_safe_token(code) {
            return Err(AuthError::Validation("Invalid or expired Google login code.".into()));
        }

        let exchange_key = format!("{EXCHANGE_PREFIX}{code}");
        let stored: Option<StoredExchangeCode> = RedisService::get_json(&exchange_key)
            .await
            .map_err(|_| AuthError::Validation("Failed to verify Google login code.".into()))?;
        let _ = RedisService::delete(&[exchange_key.as_str()]).await;

        let Some(stored) = stored else {
            return Err(AuthError::Validation("Invalid or expired Google login code.".into()));
        };

        let user = User::find(stored.user_id)
            .await
            .map_err(|error| AuthError::Validation(error.to_string()))?;
        let Some(user) = user.filter(|u| u.email.eq_ignore_ascii_case(&stored.email) && u.can_access_backoffice()) else {
            return Err(AuthError::Forbidden(
                "This account is not authorized to access the backoffice.".into(),
            ));
        };

        let ttl_minutes = settings.backoffice_token_ttl_minutes.max(1);
        let (token, expires_at) = TokenService::issue_backoffice_token(&user, ttl_minutes)
            .await
            .map_err(|error| AuthError::Validation(error.to_string()))?;

        Ok(LoginResult {
            user,
            token,
            expires_at: FormatHelper::format_timestamp(expires_at),
            ttl_minutes,
        })
    }
}

/// Compute RFC 7636 PKCE `S256` challenge (`BASE64URL(SHA256(verifier))`).
#[must_use]
pub fn pkce_code_challenge(verifier: &str) -> String {
    let digest = Sha256::digest(verifier.as_bytes());
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(digest)
}

/// Build Google's OAuth 2.0 authorization URL with PKCE and `state`.
#[must_use]
pub fn build_authorize_url(
    client_id: &str,
    redirect_uri: &str,
    state: &str,
    code_challenge: &str,
    allowed_domains: &[String],
) -> String {
    let mut serializer = url::form_urlencoded::Serializer::new(String::new());
    serializer
        .append_pair("client_id", client_id)
        .append_pair("redirect_uri", redirect_uri)
        .append_pair("response_type", "code")
        .append_pair("scope", "openid email profile")
        .append_pair("state", state)
        .append_pair("code_challenge", code_challenge)
        .append_pair("code_challenge_method", "S256")
        .append_pair("prompt", "select_account");
    if allowed_domains.len() == 1 {
        serializer.append_pair("hd", &allowed_domains[0]);
    }
    format!("{GOOGLE_AUTH_URL}?{}", serializer.finish())
}

/// Validate Google tokeninfo claims strictly and return the normalized email.
pub fn validate_google_claims(
    claims: &serde_json::Value,
    expected_client_id: &str,
    allowed_domains: &[String],
    now_unix: i64,
) -> Result<String, AuthError> {
    let aud = claims.get("aud").and_then(serde_json::Value::as_str).unwrap_or("");
    if aud != expected_client_id {
        return Err(AuthError::Validation("Google token audience mismatch.".into()));
    }

    let iss = claims.get("iss").and_then(serde_json::Value::as_str).unwrap_or("");
    if !matches!(iss, "https://accounts.google.com" | "accounts.google.com") {
        return Err(AuthError::Validation("Google token issuer mismatch.".into()));
    }

    let exp = claims
        .get("exp")
        .and_then(|value| {
            value
                .as_i64()
                .or_else(|| value.as_str().and_then(|text| text.parse::<i64>().ok()))
        })
        .unwrap_or(0);
    if exp <= now_unix {
        return Err(AuthError::Validation("Google token has expired.".into()));
    }

    let verified = match claims.get("email_verified") {
        Some(serde_json::Value::Bool(flag)) => *flag,
        Some(serde_json::Value::String(text)) => text.eq_ignore_ascii_case("true"),
        _ => false,
    };
    if !verified {
        return Err(AuthError::Forbidden("Google account email is not verified.".into()));
    }

    let email = claims
        .get("email")
        .and_then(serde_json::Value::as_str)
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty() && s.contains('@'))
        .ok_or_else(|| AuthError::Validation("Google account did not return an email address.".into()))?;

    if !allowed_domains.is_empty() {
        let domain = email.rsplit_once('@').map(|(_, d)| d).unwrap_or("");
        if !allowed_domains.iter().any(|allowed| allowed == domain) {
            return Err(AuthError::Forbidden(
                "This Google account domain is not allowed.".into(),
            ));
        }
    }

    Ok(email)
}

/// Build `/login?google_error=...` safely URL-encoded.
#[must_use]
pub fn login_error_redirect(message: &str) -> String {
    let query = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("google_error", message)
        .finish();
    format!("/login?{query}")
}

fn require_credentials(settings: &Services) -> Result<(&str, &str), AuthError> {
    let client_id = settings
        .google_client_id
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty());
    let client_secret = settings
        .google_client_secret
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty());

    match (client_id, client_secret) {
        (Some(id), Some(secret)) => Ok((id, secret)),
        _ => Err(AuthError::Validation("Google login is not configured.".into())),
    }
}

async fn exchange_code_for_id_token(
    code: &str,
    client_id: &str,
    client_secret: &str,
    redirect_uri: &str,
    code_verifier: &str,
) -> Result<String, AuthError> {
    let body = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("code", code)
        .append_pair("client_id", client_id)
        .append_pair("client_secret", client_secret)
        .append_pair("redirect_uri", redirect_uri)
        .append_pair("grant_type", "authorization_code")
        .append_pair("code_verifier", code_verifier)
        .finish();

    let response = laravel::http::client::post(GOOGLE_TOKEN_URL)
        .header("Accept", "application/json")
        .body(body, "application/x-www-form-urlencoded")
        .send()
        .await
        .map_err(|error| {
            tracing::error!(error = %error, "Google token exchange request failed");
            AuthError::Validation("Failed to verify authorization code with Google.".into())
        })?;

    if !response.successful() {
        tracing::error!(status = response.status().as_u16(), "Google token endpoint rejected code exchange");
        return Err(AuthError::Validation("Google rejected the login request. Please try again.".into()));
    }

    let decoded: serde_json::Value = serde_json::from_str(&response.text())
        .map_err(|_| AuthError::Validation("Google returned an invalid token response.".into()))?;

    decoded
        .get("id_token")
        .and_then(serde_json::Value::as_str)
        .map(ToOwned::to_owned)
        .filter(|token| !token.is_empty())
        .ok_or_else(|| AuthError::Validation("Google did not return an ID token.".into()))
}

async fn fetch_tokeninfo(id_token: &str) -> Result<serde_json::Value, AuthError> {
    let query = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("id_token", id_token)
        .finish();
    let url = format!("{GOOGLE_TOKENINFO_URL}?{query}");

    let response = laravel::http::client::get(&url)
        .header("Accept", "application/json")
        .send()
        .await
        .map_err(|error| {
            tracing::error!(error = %error, "Google tokeninfo request failed");
            AuthError::Validation("Failed to validate Google ID token.".into())
        })?;

    if !response.successful() {
        return Err(AuthError::Validation("Invalid Google ID token.".into()));
    }

    serde_json::from_str(&response.text())
        .map_err(|_| AuthError::Validation("Google returned invalid token info.".into()))
}

fn random_hex(num_bytes: usize) -> String {
    let mut rng = rand::rng();
    let bytes: Vec<u8> = (0..num_bytes).map(|_| rng.random::<u8>()).collect();
    hex::encode(bytes)
}

fn random_url_safe(num_bytes: usize) -> String {
    let mut rng = rand::rng();
    let bytes: Vec<u8> = (0..num_bytes).map(|_| rng.random::<u8>()).collect();
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

fn is_safe_token(token: &str) -> bool {
    token.len() >= 16
        && token.len() <= 128
        && token.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}
