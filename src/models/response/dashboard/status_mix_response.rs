//! `StatusMix`: dashboard payload.

use serde::Serialize;

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct StatusMix {
    pub success: i64,
    pub pending: i64,
    #[serde(rename = "failedExpired")]
    pub failed_expired: i64,
    #[serde(rename = "successDeg")]
    pub success_deg: f64,
    #[serde(rename = "pendingDeg")]
    pub pending_deg: f64,
}
