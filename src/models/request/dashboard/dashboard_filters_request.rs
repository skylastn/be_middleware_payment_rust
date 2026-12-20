//! `DashboardFiltersRequest`: the resolved filters of a dashboard query.

/// The resolved date range and repository filter of a dashboard request.
#[derive(Debug, Clone)]
pub struct DashboardFiltersRequest {
    pub start: laravel::time::Timestamp,
    pub end: laravel::time::Timestamp,
    pub start_date: String,
    pub end_date: String,
    pub payment_repository_id: Option<String>,
}
