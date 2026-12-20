//! `PermissionResponse`: one permission inside an access role resource.

use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct PermissionResponse {
    pub resource: String,
    pub resource_label: String,
    pub scope: String,
    pub can_write: bool,
    pub payment_repository_ids: Vec<String>,
    pub project_ids: Vec<i64>,
}
