//! Payment repository lookup (`PaymentRepositoryService`).
//!
//! Credentials live in `payment_repositories.value`, a JSON document. This
//! service resolves the repository of a gateway for a mode, or by id, and
//! never logs the credential values.

use crate::enums::PaymentModeType;
use crate::models::PaymentRepository;

pub struct PaymentRepositoryService;

impl PaymentRepositoryService {
    /// Resolve the repository a transaction uses.
    ///
    /// An explicit id wins; otherwise the gateway's repository for the mode is
    /// used. A missing mode falls back to the configured default, as the PHP
    /// service does.
    pub async fn resolve(
        gateway_key: &str,
        mode: Option<PaymentModeType>,
        id: Option<&str>,
    ) -> laravel::Result<Option<PaymentRepository>> {
        if let Some(id) = id.filter(|id| !id.is_empty()) {
            return Self::by_id(id).await;
        }

        let mode = mode.unwrap_or_else(|| {
            if laravel::config().section::<crate::config::services::Services>().default_sandbox {
                PaymentModeType::Prod
            } else {
                PaymentModeType::Sandbox
            }
        });

        Self::by_gateway_key(gateway_key, mode).await
    }

    /// One repository by its UUID, ignoring soft-deleted rows.
    pub async fn by_id(id: &str) -> laravel::Result<Option<PaymentRepository>> {
        PaymentRepository::query()
            .filter(PaymentRepository::id.eq(id))
            .filter(PaymentRepository::deleted_at.is_null())
            .first()
            .await
    }

    /// The repository whose `client_key` matches, for inbound Bank AGI SNAP
    /// authentication (AGI issues the key to us).
    pub async fn by_snap_client_key(client_key: &str) -> laravel::Result<Option<PaymentRepository>> {
        Self::first_matching(&["client_key"], client_key).await
    }

    /// The repository whose Paprika client key matches, as
    /// `findByGatewayAndClientKey`: `api_client`, then `api_key_paprika`.
    pub async fn by_paprika_client_key(client_key: &str) -> laravel::Result<Option<PaymentRepository>> {
        Self::first_matching(&["api_client", "api_key_paprika"], client_key).await
    }

    /// The newest repository holding `value` under any of `keys`.
    ///
    /// The newest row wins because old rows survive in the shared database and
    /// a re-registered credential should supersede the previous one.
    async fn first_matching(keys: &[&str], value: &str) -> laravel::Result<Option<PaymentRepository>> {
        let repositories = PaymentRepository::query()
            .filter(PaymentRepository::deleted_at.is_null())
            .order_by(PaymentRepository::created_at.desc())
            .get()
            .await?;

        Ok(repositories.into_iter().find(|repository| {
            keys.iter()
                .any(|key| repository.credential_str(key) == Some(value))
        }))
    }

    /// The repository of a gateway in one mode.
    ///
    /// A gateway key is not unique in the table (rows accumulate across
    /// deployments and test runs), so every gateway with that key is
    /// considered and the newest repository wins.
    pub async fn by_gateway_key(
        gateway_key: &str,
        mode: PaymentModeType,
    ) -> laravel::Result<Option<PaymentRepository>> {
        let gateway_ids: Vec<String> = crate::models::PaymentGateway::query()
            .filter(crate::models::PaymentGateway::key.eq(gateway_key))
            .pluck(crate::models::PaymentGateway::id)
            .await?;

        if gateway_ids.is_empty() {
            return Ok(None);
        }

        PaymentRepository::query()
            .filter(PaymentRepository::payment_gateway_id.is_in(gateway_ids))
            .filter(PaymentRepository::mode.eq(mode))
            .filter(PaymentRepository::deleted_at.is_null())
            .order_by(PaymentRepository::created_at.desc())
            .first()
            .await
    }
}
