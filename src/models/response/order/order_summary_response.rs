//! `OrderSummary`: the aggregate a summary endpoint returns.

use std::collections::BTreeMap;

use laravel::numeric::Decimal;

use crate::models::response::order::StatusSummary;

/// The aggregate a summary endpoint returns.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct OrderSummary {
    pub total_orders: i64,
    pub total_amount: Decimal,
    pub average_amount: Decimal,
    pub status_breakdown: BTreeMap<String, StatusSummary>,
}
