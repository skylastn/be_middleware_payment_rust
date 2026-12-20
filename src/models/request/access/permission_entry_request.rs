//! One permission to store (`AccessRoleRepository`).

use crate::enums::{AccessResource, AccessScope};

/// One permission to store: its resource, scope, write flag, and targets.
#[derive(Debug, Clone)]
pub struct PermissionEntry {
    pub resource: AccessResource,
    pub scope: AccessScope,
    pub can_write: bool,
    pub repository_ids: Vec<String>,
    pub project_ids: Vec<i64>,
}
