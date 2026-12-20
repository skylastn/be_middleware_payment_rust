//! Record-level target of a permission (`access_role_permission_targets`).

use laravel::model::model;
use laravel::time::Timestamp;

#[model]
pub struct AccessRolePermissionTarget {
    pub id: i64,
    pub access_role_permission_id: i64,
    pub payment_repository_id: Option<String>,
    pub project_id: Option<i64>,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
}
