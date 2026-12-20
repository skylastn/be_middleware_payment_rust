//! `MethodFilters`: the filters accepted by the discovery endpoints.

/// Filters accepted by the discovery endpoints.
#[derive(Debug, Clone, Default)]
pub struct MethodFilters {
    /// Category keys, matched against the method key or its category key.
    pub categories_key: Vec<String>,
    /// Gateway UUID or gateway key.
    pub payment_gateway_id: Option<String>,
    /// Gateway key, from `payment_gateway_key` / `from`.
    pub payment_gateway_key: Option<String>,
    /// `Some(true)` only active methods, `None` everything.
    pub is_active: Option<bool>,
    /// Free-text search over key, name, bank code, category, and gateway.
    pub search: Option<String>,
}
