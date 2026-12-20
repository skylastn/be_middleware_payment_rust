//! `DashboardData`: dashboard payload.

use serde::Serialize;
use std::collections::BTreeMap;

use crate::models::response::dashboard::{
    DashboardFilters, DashboardSummary, ModeCount, ProjectCard, RecentOrder, RepositoryCard,
    StatusMix,
};

/// The whole dashboard payload.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct DashboardData {
    pub summary: DashboardSummary,
    #[serde(rename = "statusCounts")]
    pub status_counts: BTreeMap<String, i64>,
    #[serde(rename = "statusMix")]
    pub status_mix: StatusMix,
    #[serde(rename = "modeCounts")]
    pub mode_counts: Vec<ModeCount>,
    #[serde(rename = "recentOrders")]
    pub recent_orders: Vec<RecentOrder>,
    pub projects: Vec<ProjectCard>,
    pub repositories: Vec<RepositoryCard>,
    pub filters: DashboardFilters,
    #[serde(rename = "updatedAt")]
    pub updated_at: String,
}
