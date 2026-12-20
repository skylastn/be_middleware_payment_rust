//! `HistoryFilters`: the filters of a history request.

/// Filters of a history request.
#[derive(Debug, Clone, Default)]
pub struct HistoryFilters {
    pub limit: u64,
    pub page: u64,
    pub start_date: Option<String>,
    pub end_date: Option<String>,
    pub starting_after: Option<String>,
    pub ending_before: Option<String>,
}
