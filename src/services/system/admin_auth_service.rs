//! Backoffice authentication (`App\Services\System\AdminAuthService`).
//!
//! Login is by email OTP only: there is no password login. The OTP is stored
//! hashed in Redis and verified with bcrypt, so hashes written by the PHP app
//! stay valid.

use chrono::Utc;
use laravel::hash;

use crate::config::services::Services;
use crate::enums::OtpPurpose;
use crate::exceptions::AuthError;
use crate::models::response::auth::{LoginResult, OtpRequested};
use crate::models::User;
use crate::repositories::system::admin_otp_repository::{AdminOtpRepository, MAX_ATTEMPTS};
use crate::services::system::token_service::TokenService;


pub struct AdminAuthService;

impl AdminAuthService {
    /// Issue a one-time login code for a backoffice account.
    pub async fn request_login_otp(email: &str, settings: &Services, expose_code: bool) -> Result<OtpRequested, AuthError> {
        let email = email.trim().to_lowercase();
        let purpose = OtpPurpose::AdminLogin;

        let user = User::first_where(User::email.eq(email.as_str()))
            .await
            .map_err(|error| AuthError::Validation(error.to_string()))?;

        if user.is_none_or(|user| !user.can_access_backoffice()) {
            return Err(AuthError::Validation(
                "Unable to start a login for this email address.".into(),
            ));
        }

        let remaining =
            AdminOtpRepository::resend_cooldown_remaining(&email, purpose, settings.admin_otp_resend_cooldown_seconds)
                .await
                .map_err(|error| AuthError::Validation(error.to_string()))?;
        if remaining > 0 {
            return Err(AuthError::Validation(format!(
                "Please wait {remaining} seconds before requesting another code."
            )));
        }

        let max_per_day = settings.admin_otp_max_per_day;
        if max_per_day > 0 {
            let sent = AdminOtpRepository::daily_send_count(&email)
                .await
                .map_err(|error| AuthError::Validation(error.to_string()))?;
            if sent >= max_per_day {
                let seconds = AdminOtpRepository::seconds_until_daily_reset(&email)
                    .await
                    .unwrap_or(60);
                let minutes = seconds.div_ceil(60);

                return Err(AuthError::Validation(format!(
                    "You have reached the limit of {max_per_day} login codes per day. Try again in {minutes} minutes."
                )));
            }
        }

        let ttl_minutes = settings.admin_otp_ttl_minutes.max(1);
        let code = generate_code();
        let code_hash = hash::make(&code)
            .await
            .map_err(|error| AuthError::Validation(error.to_string()))?;

        // Counted only for codes that are really issued, so a rejected
        // request never burns the daily quota.
        AdminOtpRepository::increment_daily_send_count(&email)
            .await
            .map_err(|error| AuthError::Validation(error.to_string()))?;
        AdminOtpRepository::put(&email, purpose, code_hash.as_str(), (ttl_minutes * 60) as i64)
            .await
            .map_err(|error| AuthError::Validation(error.to_string()))?;

        crate::jobs::SendAdminOtpMail {
            email: email.clone(),
            code: code.clone(),
            ttl_minutes: ttl_minutes as i64,
        }
        .dispatch()
        .await
        .map_err(|error| AuthError::Validation(error.to_string()))?;

        let expires_at = Utc::now() + chrono::Duration::minutes(ttl_minutes as i64);

        let mut response = OtpRequested {
            email,
            expires_at: expires_at.to_rfc3339(),
            ttl_minutes,
            code: None,
        };
        // Never leak the OTP code in production even if ADMIN_OTP_EXPOSE_CODE is misconfigured.
        let env = &laravel::config().app.env;
        if expose_code && !env.is_production() && matches!(env, laravel::config::app::Environment::Local | laravel::config::app::Environment::Testing) {
            response.code = Some(code);
        }

        Ok(response)
    }

    /// Verify the code and issue a backoffice token.
    pub async fn verify_login_otp(
        email: &str,
        code: &str,
        settings: &Services,
    ) -> Result<LoginResult, AuthError> {
        let email = email.trim().to_lowercase();
        let purpose = OtpPurpose::AdminLogin;

        let Some(otp) = AdminOtpRepository::get(&email, purpose)
            .await
            .map_err(|error| AuthError::Validation(error.to_string()))?
        else {
            return Err(AuthError::Validation(
                "The code is invalid or has expired. Request a new one.".into(),
            ));
        };

        if otp.attempts >= MAX_ATTEMPTS {
            let _ = AdminOtpRepository::consume(&email, purpose).await;

            return Err(AuthError::Validation("Too many attempts. Request a new code.".into()));
        }

        if !hash::check(code, &laravel::hash::PasswordHash::from(otp.code_hash.clone())).await {
            let _ = AdminOtpRepository::increment_attempts(&email, purpose).await;

            return Err(AuthError::Validation(
                "The code is invalid or has expired. Request a new one.".into(),
            ));
        }

        let user = User::first_where(User::email.eq(email.as_str()))
            .await
            .map_err(|error| AuthError::Validation(error.to_string()))?;

        let Some(user) = user.filter(User::can_access_backoffice) else {
            let _ = AdminOtpRepository::consume(&email, purpose).await;

            return Err(AuthError::Validation(
                "Unable to complete a login for this email address.".into(),
            ));
        };

        let _ = AdminOtpRepository::consume(&email, purpose).await;

        let (token, expires_at) = TokenService::issue_backoffice_token(&user, settings.backoffice_token_ttl_minutes)
            .await
            .map_err(|error| AuthError::Validation(error.to_string()))?;

        Ok(LoginResult {
            user,
            token,
            expires_at: format_timestamp(expires_at),
            ttl_minutes: settings.backoffice_token_ttl_minutes.max(1),
        })
    }
}

fn generate_code() -> String {
    use rand::RngExt as _;

    let mut rng = rand::rng();
    format!("{:06}", rng.random_range(0..1_000_000))
}

fn format_timestamp(timestamp: laravel::time::Timestamp) -> String {
    crate::support::FormatHelper::format_timestamp(timestamp)
}
