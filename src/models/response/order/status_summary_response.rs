//! `StatusSummary`: one row of a status breakdown.

use laravel::numeric::Decimal;

/// One row of a status breakdown.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StatusSummary {
    pub count: i64,
    pub amount: Decimal,
}
