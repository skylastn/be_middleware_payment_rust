//! `HistoryItem`: one normalized transaction row.

use serde::Serialize;

/// One normalized transaction row.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct HistoryItem {
    pub id: String,
    pub reference: String,
    pub amount: f64,
    pub currency: String,
    pub status: String,
    pub payment_method: String,
    pub customer: String,
    pub created_at: Option<String>,
    pub raw: serde_json::Value,
}
