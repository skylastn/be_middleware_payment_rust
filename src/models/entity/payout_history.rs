//! Audit trail of one payout (`payout_histories`).

use laravel::model::model;
use laravel::time::Timestamp;

#[model]
pub struct PayoutHistory {
    pub id: String,
    pub payout_id: String,
    pub action: String,
    pub status: String,
    pub message: Option<String>,
    pub metadata: Option<serde_json::Value>,
    pub performed_at: Timestamp,
}
