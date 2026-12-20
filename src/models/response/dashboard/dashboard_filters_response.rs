//! `DashboardFilters`: dashboard payload.

use serde::Serialize;

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct DashboardFilters {
    #[serde(rename = "startDate")]
    pub start_date: String,
    #[serde(rename = "endDate")]
    pub end_date: String,
    #[serde(rename = "paymentRepositoryId")]
    pub payment_repository_id: Option<String>,
}
