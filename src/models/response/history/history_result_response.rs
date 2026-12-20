//! `HistoryResult`: the answer of one gateway history inquiry.

use serde::Serialize;

use crate::models::response::history::HistoryItem;

/// The answer of one gateway history inquiry.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct HistoryResult {
    pub gateway: String,
    pub has_more: bool,
    pub total: usize,
    pub items: Vec<HistoryItem>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}
