//! Redis helpers (`App\Services\System\RedisService`).
//!
//! The keys and value shapes are the PHP app's, so a token written by one
//! process is readable by the other during the cutover:
//!
//! | Key | Value |
//! | --- | --- |
//! | `payment_token:{token}` | `{project_id, project_value, reference}` |
//! | `snap_token:{token}` | `{client_key, created_at}` |
//! | `admin_otp:{purpose}:{email}` | `{code_hash, attempts}` |
//!
//! Laravel's Redis facade adds the `REDIS_PREFIX` (derived from `APP_NAME`) to
//! every key it touches, so this service prefixes every key the same way.

use serde::{Serialize, de::DeserializeOwned};

/// Default lifetime of a payment token: two hours.
pub const DEFAULT_TTL: u64 = 7200;

/// Redis-backed helpers shared by the checkout and backoffice flows.
pub struct RedisService;

impl RedisService {
    /// Prefix a logical key as Laravel's Redis facade does (`REDIS_PREFIX`).
    pub fn key(key: &str) -> String {
        format!("{}{}", crate::config::redis::redis_key_prefix(), key)
    }

    /// Read a JSON value, returning `None` when the key is missing.
    pub async fn get_json<T: DeserializeOwned>(key: &str) -> laravel::Result<Option<T>> {
        match laravel::redis::get(Self::key(key)).await? {
            Some(text) => Ok(serde_json::from_str(&text).ok()),
            None => Ok(None),
        }
    }

    /// Store a JSON value, optionally with a TTL in seconds.
    pub async fn set_json<T: Serialize>(key: &str, value: &T, ttl: Option<u64>) -> laravel::Result<bool> {
        let payload = serde_json::to_string(value).map_err(|error| laravel::Error::msg(error.to_string()))?;
        let key = Self::key(key);

        match ttl {
            Some(seconds) if seconds > 0 => {
                laravel::redis::set_ex(key, payload, std::time::Duration::from_secs(seconds)).await?;

                Ok(true)
            }
            _ => {
                laravel::redis::set(key, payload).await?;

                Ok(true)
            }
        }
    }

    /// Delete one or more keys, returning how many existed.
    pub async fn delete(keys: &[&str]) -> laravel::Result<usize> {
        if keys.is_empty() {
            return Ok(0);
        }

        let prefixed: Vec<String> = keys.iter().map(|key| Self::key(key)).collect();

        laravel::redis::del(prefixed).await
    }

    /// Remaining lifetime of a key in seconds (`-1` without expiry, `-2` missing).
    pub async fn ttl(key: &str) -> laravel::Result<isize> {
        Ok(laravel::redis::ttl(Self::key(key)).await?.raw())
    }

    /// Take a short-lived lock. Fails open, as the PHP service does, so a
    /// Redis outage never blocks a payment.
    pub async fn lock(key: &str, ttl_seconds: u64) -> bool {
        let Ok(connection) = laravel::redis::connection("default") else {
            return true; // fail-open, as the PHP service
        };

        // SET key 1 EX ttl NX
        connection
            .command::<Option<String>>("SET")
            .arg(Self::key(key))
            .arg(1)
            .arg("EX")
            .arg(ttl_seconds)
            .arg("NX")
            .await
            .map(|result| result.is_some())
            .unwrap_or(true)
    }

    /// Release a lock, ignoring errors.
    pub async fn unlock(key: &str) -> bool {
        Self::delete(&[key]).await.map(|deleted| deleted > 0).unwrap_or(false)
    }

    /// Create a single-use checkout token for an order.
    pub async fn generate_payment_token(
        project_id: i64,
        project_value: &str,
        reference: &str,
        ttl: u64,
    ) -> laravel::Result<String> {
        // The generator is not `Send`, so it must not live across an await.
        let token = {
            use rand::RngExt as _;

            const CHARSET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
            let mut rng = rand::rng();

            (0..40)
                .map(|_| CHARSET[rng.random_range(0..CHARSET.len())] as char)
                .collect::<String>()
        };

        let payload = serde_json::json!({
            "project_id": project_id,
            "project_value": project_value,
            "reference": reference,
        });

        Self::set_json(&format!("payment_token:{token}"), &payload, Some(ttl)).await?;

        Ok(token)
    }

    /// Read a checkout token's payload.
    pub async fn get_payment_token(token: &str) -> laravel::Result<Option<serde_json::Value>> {
        Self::get_json::<serde_json::Value>(&format!("payment_token:{token}")).await
    }

    /// Invalidate a checkout token.
    pub async fn delete_payment_token(token: &str) -> laravel::Result<()> {
        Self::delete(&[&format!("payment_token:{token}")]).await?;

        Ok(())
    }

    /// Cache a Snap access token for a gateway.
    pub async fn store_snap_access_token(token: &str, client_key: &str, ttl: u64) -> laravel::Result<()> {
        let payload = serde_json::json!({
            "client_key": client_key,
            "created_at": chrono::Utc::now().timestamp(),
        });

        Self::set_json(&format!("snap_token:{token}"), &payload, Some(ttl)).await?;

        Ok(())
    }

    /// Read a cached Snap access token.
    pub async fn get_snap_access_token(token: &str) -> laravel::Result<Option<serde_json::Value>> {
        Self::get_json::<serde_json::Value>(&format!("snap_token:{token}")).await
    }
}
