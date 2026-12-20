//! `QueuedJob`: one queued job, as the monitor shows it.

use serde_json::Value;

/// One queued job, as the monitor shows it.
#[derive(Debug, Clone, serde::Serialize, PartialEq)]
pub struct QueuedJob {
    pub id: Value,
    pub uuid: String,
    pub name: String,
    pub full_name: String,
    pub queue: String,
    pub status: String,
    pub attempts: i64,
    pub max_tries: Value,
    pub timeout: Value,
    pub created_at: Option<String>,
    pub scheduled_for: Option<String>,
    pub raw_payload: Value,
}
