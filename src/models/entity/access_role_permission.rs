//! One resource permission of an access role (`access_role_permissions`).

use laravel::model::model;
use laravel::time::Timestamp;

use crate::enums::{AccessResource, AccessScope};

#[model]
pub struct AccessRolePermission {
    pub id: i64,
    pub access_role_id: i64,
    pub resource: AccessResource,
    pub scope: AccessScope,
    pub can_write: bool,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
}
