//! Backoffice access role (`access_roles`).

use laravel::model::model;
use laravel::time::Timestamp;

#[model]
pub struct AccessRole {
    pub id: i64,
    pub name: String,
    pub key: String,
    pub description: Option<String>,
    pub is_active: bool,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
}
