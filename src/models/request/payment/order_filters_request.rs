//! `OrderFilters`: every filter the order list and summary accept.

/// Every filter the order list and summary accept.
#[derive(Debug, Clone, Default)]
pub struct OrderFilters {
    pub per_page: u64,
    pub page: u64,
    pub search: Option<String>,
    pub mode: Option<String>,
    pub status: Option<String>,
    pub r#type: Option<String>,
    pub start_date: Option<String>,
    pub end_date: Option<String>,
    pub payment_repository_id: Option<String>,
    /// Comma separated, already normalized.
    pub email: Option<String>,
    pub hour: Option<String>,
    pub start_time: Option<String>,
    pub end_time: Option<String>,
    /// Repository ids the user may see; `None` is unrestricted.
    pub allowed_repository_ids: Option<Vec<String>>,
}
