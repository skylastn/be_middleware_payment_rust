//! `NotifyQrisRequest` (UAT operator endpoints).

use serde::Deserialize;

#[derive(Debug, Deserialize)]
pub struct NotifyQrisRequest {
    pub reference: String,
    #[serde(rename = "latestTransactionStatus")]
    pub latest_transaction_status: String,
    pub amount: Option<serde_json::Value>,
}
