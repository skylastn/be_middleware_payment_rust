//! `DashboardSummary`: dashboard payload.

use serde::Serialize;

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct DashboardSummary {
    pub orders: i64,
    #[serde(rename = "paidOrders")]
    pub paid_orders: i64,
    #[serde(rename = "pendingOrders")]
    pub pending_orders: i64,
    #[serde(rename = "failedOrders")]
    pub failed_orders: i64,
    pub projects: i64,
    #[serde(rename = "paymentGateways")]
    pub payment_gateways: i64,
    #[serde(rename = "paymentRepositories")]
    pub payment_repositories: i64,
    #[serde(rename = "paymentMethods")]
    pub payment_methods: i64,
}
