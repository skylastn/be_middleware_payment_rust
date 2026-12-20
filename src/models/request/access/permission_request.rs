//! One entry of the `permissions` array (`SaveAccessRoleRequest`).

use serde::Deserialize;

/// One entry of `permissions`.
#[derive(Debug, Clone, Deserialize)]
pub struct PermissionRequest {
    pub resource: String,
    pub scope: String,
    #[serde(default)]
    pub can_write: bool,
    #[serde(default)]
    pub payment_repository_ids: Vec<String>,
    #[serde(default)]
    pub project_ids: Vec<i64>,
}
