//! `QueueOverview`: queue counts and connection details.

use serde_json::Value;

/// Queue counts and connection details.
#[derive(Debug, Clone, serde::Serialize, PartialEq, Default)]
pub struct QueueOverview {
    pub driver: String,
    pub default_queue: String,
    pub pending: i64,
    pub scheduled: i64,
    pub reserved: i64,
    pub failed: i64,
    pub details: Value,
    pub timestamp: String,
}
