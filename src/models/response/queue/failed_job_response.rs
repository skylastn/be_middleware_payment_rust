//! `FailedJob`: one failed job row, as the backoffice reads it.

use serde_json::Value;

/// One failed job row, in the shape the backoffice reads (PHP's
/// `getFailedJobs` transform): the summary is cut to 200 characters, the full
/// exception and decoded payload ride along for the details dialog.
#[derive(Debug, Clone, serde::Serialize, PartialEq)]
pub struct FailedJob {
    pub id: String,
    pub uuid: String,
    pub connection: String,
    pub queue: String,
    pub name: String,
    pub full_name: String,
    pub failed_at: Option<String>,
    pub exception_summary: String,
    pub exception_full: String,
    pub payload: Value,
}
