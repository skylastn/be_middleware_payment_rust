//! `GenerateQrRequest` (UAT operator endpoints).

use serde::Deserialize;

#[derive(Debug, Deserialize)]
pub struct GenerateQrRequest {
    #[serde(rename = "repositoryId")]
    pub repository_id: String,
    pub amount: serde_json::Value,
    #[serde(rename = "expiryPeriod")]
    pub expiry_period: Option<i64>,
}
