//! The role attached to a user, as the list shows it.

use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct AccessRoleSummary {
    pub id: i64,
    pub name: String,
    pub key: String,
    pub is_active: bool,
}
