//! Admin OTP storage in Redis (`App\Repository\System\AdminOtpRepository`).
//!
//! The key layout and the JSON shape are the PHP app's, so a code issued by
//! one process verifies in the other:
//!
//! - `admin_otp:{purpose}:{email}` → `{"code_hash": "...", "attempts": 0}`
//! - `admin_otp:daily:{email}:{Ymd}` → counter of codes issued today

use chrono::{Local, TimeZone, Utc};
use laravel::redis::Commands;

use crate::enums::OtpPurpose;
use crate::models::StoredOtp;

/// Maximum wrong-code attempts per OTP, as the PHP repository.
pub const MAX_ATTEMPTS: u32 = 5;

pub struct AdminOtpRepository;

impl AdminOtpRepository {
    fn key(email: &str, purpose: OtpPurpose) -> String {
        crate::services::RedisService::key(&format!(
            "admin_otp:{}:{}",
            purpose.as_str(),
            normalize_email(email)
        ))
    }

    fn daily_key(email: &str) -> String {
        crate::services::RedisService::key(&format!(
            "admin_otp:daily:{}:{}",
            normalize_email(email),
            Local::now().format("%Y%m%d")
        ))
    }

    /// Store a new OTP, replacing any previous one.
    pub async fn put(
        email: &str,
        purpose: OtpPurpose,
        code_hash: &str,
        ttl_seconds: i64,
    ) -> laravel::Result<()> {
        let payload = StoredOtp {
            code_hash: code_hash.to_owned(),
            attempts: 0,
        };
        let json = serde_json::to_string(&payload).unwrap_or_default();

        laravel::redis::connection("default")?
            .set_ex(Self::key(email, purpose), json, ttl_seconds.max(1) as u64)
            .await?;

        Ok(())
    }

    /// Read the stored OTP, `None` when absent or unreadable.
    pub async fn get(email: &str, purpose: OtpPurpose) -> laravel::Result<Option<StoredOtp>> {
        let raw: Option<String> = laravel::redis::connection("default")?
            .get(Self::key(email, purpose))
            .await?;

        Ok(raw.and_then(|text| serde_json::from_str::<StoredOtp>(&text).ok()).filter(|otp| !otp.code_hash.is_empty()))
    }

    /// Count one wrong attempt, keeping the remaining TTL.
    pub async fn increment_attempts(email: &str, purpose: OtpPurpose) -> laravel::Result<u32> {
        let Some(mut otp) = Self::get(email, purpose).await? else {
            return Ok(0);
        };

        otp.attempts += 1;
        let ttl = Self::ttl(email, purpose).await?;

        let json = serde_json::to_string(&otp).unwrap_or_default();
        laravel::redis::connection("default")?
            .set_ex(Self::key(email, purpose), json, if ttl > 0 { ttl as u64 } else { 1 })
            .await?;

        Ok(otp.attempts)
    }

    /// Delete the OTP, after a successful or exhausted verification.
    pub async fn consume(email: &str, purpose: OtpPurpose) -> laravel::Result<()> {
        laravel::redis::connection("default")?
            .del(Self::key(email, purpose))
            .await?;

        Ok(())
    }

    /// Remaining TTL of the OTP in seconds (`-1` without expiry, `-2` missing).
    pub async fn ttl(email: &str, purpose: OtpPurpose) -> laravel::Result<isize> {
        Ok(laravel::redis::connection("default")?
            .ttl(Self::key(email, purpose))
            .await?
            .raw())
    }

    /// Seconds left before another OTP may be requested, 0 when allowed.
    pub async fn resend_cooldown_remaining(
        email: &str,
        purpose: OtpPurpose,
        cooldown_seconds: u64,
    ) -> laravel::Result<u64> {
        if cooldown_seconds == 0 {
            return Ok(0);
        }

        let ttl = Self::ttl(email, purpose).await?;

        Ok(if ttl > 0 {
            (ttl as u64).min(cooldown_seconds)
        } else {
            0
        })
    }

    /// How many codes were issued for this email today.
    pub async fn daily_send_count(email: &str) -> laravel::Result<u64> {
        let raw: Option<String> = laravel::redis::connection("default")?
            .get(Self::daily_key(email))
            .await?;

        Ok(raw.and_then(|text| text.parse::<u64>().ok()).unwrap_or(0))
    }

    /// Record one issued code; the counter expires at the end of the day.
    pub async fn increment_daily_send_count(email: &str) -> laravel::Result<u64> {
        let key = Self::daily_key(email);
        let mut connection = laravel::redis::connection("default")?;

        let exists: bool = connection.exists(key.as_str()).await?;

        if exists {
            let count: isize = connection.incr(key.as_str(), 1).await?;

            return Ok(count.max(0) as u64);
        }

        connection
            .set_ex(key.as_str(), "1", Self::seconds_until_tomorrow().max(1))
            .await?;

        Ok(1)
    }

    /// Seconds until the daily quota resets, for the error message.
    pub async fn seconds_until_daily_reset(email: &str) -> laravel::Result<u64> {
        let ttl = laravel::redis::connection("default")?
            .ttl(Self::daily_key(email))
            .await?
            .raw();

        Ok(if ttl > 0 {
            ttl as u64
        } else {
            Self::seconds_until_tomorrow()
        })
    }

    /// Seconds until midnight, local time, as the PHP helper computes it.
    fn seconds_until_tomorrow() -> u64 {
        let now = Local::now();
        let tomorrow = now
            .date_naive()
            .succ_opt()
            .and_then(|date| date.and_hms_opt(0, 0, 0))
            .and_then(|naive| Local.from_local_datetime(&naive).single())
            .unwrap_or(now + chrono::Duration::days(1));

        (tomorrow - now).num_seconds().max(1) as u64
    }
}

fn normalize_email(email: &str) -> String {
    email.trim().to_lowercase()
}

/// Whether the daily counter key belongs to today, in the server's timezone.
pub fn is_today(timestamp: i64) -> bool {
    Utc.timestamp_opt(timestamp, 0)
        .single()
        .is_some_and(|date| date.date_naive() == Utc::now().date_naive())
}
