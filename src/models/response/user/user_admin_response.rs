//! `UserAdminResource` (`app/Model/Response/Auth`).

use serde::Serialize;

use crate::models::response::access::AccessRoleSummary;

/// The user shape the backoffice consumes.
#[derive(Debug, Clone, Serialize)]
pub struct UserAdminResponse {
    pub id: i64,
    pub name: String,
    pub email: String,
    pub role: String,
    pub access_role_id: Option<i64>,
    pub access_role: Option<AccessRoleSummary>,
    /// The permission map, only on the `/admin/me` answer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub access: Option<serde_json::Value>,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
}
