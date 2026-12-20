//! `AccessRoleResource` (`app/Model/Response/Access`).

use serde::Serialize;

use crate::models::response::access::PermissionResponse;

#[derive(Debug, Clone, Serialize)]
pub struct AccessRoleResponse {
    pub id: i64,
    pub name: String,
    pub key: String,
    pub description: Option<String>,
    pub is_active: bool,
    pub permissions: Vec<PermissionResponse>,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
}

