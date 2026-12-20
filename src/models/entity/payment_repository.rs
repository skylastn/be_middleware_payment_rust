//! Gateway credential set, one per gateway and mode (`payment_repositories`).
//!
//! `value` is a JSON document holding the gateway's credentials. It is
//! skipped from serialization by default; admin-only responses re-add it.

use laravel::model::model;
use laravel::time::Timestamp;

use crate::enums::PaymentModeType;

#[model(hooks)]
pub struct PaymentRepository {
    pub id: String,
    pub payment_gateway_id: String,
    pub key: Option<String>,
    pub mode: PaymentModeType,
    #[serde(skip)]
    pub value: serde_json::Value,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
    pub deleted_at: Option<Timestamp>,
}

impl PaymentRepository {
    /// Credential map of the repository, empty when the column isn't an object.
    pub fn credentials(&self) -> &serde_json::Map<String, serde_json::Value> {
        static EMPTY: std::sync::OnceLock<serde_json::Map<String, serde_json::Value>> =
            std::sync::OnceLock::new();

        self.value
            .as_object()
            .unwrap_or_else(|| EMPTY.get_or_init(serde_json::Map::new))
    }

    /// One credential by its key, as `$repo->getValue()['key'] ?? null`.
    pub fn credential(&self, key: &str) -> Option<&serde_json::Value> {
        self.credentials().get(key)
    }

    /// One credential as a string.
    pub fn credential_str(&self, key: &str) -> Option<&str> {
        self.credential(key).and_then(serde_json::Value::as_str)
    }
}

impl laravel::model::Hooks for PaymentRepository {
    /// A UUID primary key has no database default, so a create without one
    /// would fail: the hook fills it in, as the PHP model's boot does.
    async fn creating(draft: &mut laravel::model::Draft<Self>) -> laravel::Result<()> {
        if draft.get(Self::id).is_none_or(|id| id.is_empty()) {
            draft.set(Self::id, uuid::Uuid::new_v4().to_string());
        }

        Ok(())
    }
}
