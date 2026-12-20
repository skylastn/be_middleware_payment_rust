//! `RecentOrder`: dashboard payload.

use serde::Serialize;

/// One recent order, as the dashboard card shows it.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct RecentOrder {
    pub reference: String,
    pub r#type: String,
    #[serde(rename = "paymentMethod")]
    pub payment_method: String,
    pub status: String,
    #[serde(rename = "statusClass")]
    pub status_class: String,
    pub mode: String,
    #[serde(rename = "createdAt")]
    pub created_at: Option<String>,
}
