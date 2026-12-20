//! Status transition audit log (`order_histories`).

use laravel::model::model;
use laravel::time::Timestamp;

#[model(hooks)]
pub struct OrderHistory {
    pub id: String,
    pub order_id: String,
    pub reference: String,
    pub from_status: Option<String>,
    pub to_status: String,
    pub source: String,
    pub description: Option<String>,
    pub payload: Option<serde_json::Value>,
    pub created_at: Timestamp,
}

impl laravel::model::Hooks for OrderHistory {
    /// A UUID primary key has no database default, so a create without one
    /// would fail: the hook fills it in, as the PHP model's boot does.
    async fn creating(draft: &mut laravel::model::Draft<Self>) -> laravel::Result<()> {
        if draft.get(Self::id).is_none_or(|id| id.is_empty()) {
            draft.set(Self::id, uuid::Uuid::new_v4().to_string());
        }

        Ok(())
    }
}
