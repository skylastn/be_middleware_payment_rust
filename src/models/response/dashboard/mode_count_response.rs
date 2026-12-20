//! `ModeCount`: dashboard payload.

use serde::Serialize;

/// One entry of a mode breakdown.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ModeCount {
    pub mode: String,
    pub total: i64,
}
