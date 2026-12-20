//! Gateway adapter record (`payment_gateways`).

use laravel::model::model;
use laravel::time::Timestamp;

#[model(table = "payment_gateways", hooks)]
pub struct PaymentGateway {
    pub id: String,
    pub key: String,
    pub name: String,
    pub description: String,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
    pub deleted_at: Option<Timestamp>,
}

impl laravel::model::Hooks for PaymentGateway {
    /// A UUID primary key has no database default, so a create without one
    /// would fail: the hook fills it in, as the PHP model's boot does.
    async fn creating(draft: &mut laravel::model::Draft<Self>) -> laravel::Result<()> {
        if draft.get(Self::id).is_none_or(|id| id.is_empty()) {
            draft.set(Self::id, uuid::Uuid::new_v4().to_string());
        }

        Ok(())
    }
}
