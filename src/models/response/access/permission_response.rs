//! `Permission`: one resource permission, resolved for a user.

use crate::enums::AccessScope;

/// One resource permission, resolved for a user.
#[derive(Debug, Clone, PartialEq)]
pub struct Permission {
    pub scope: AccessScope,
    pub can_write: bool,
    pub repository_ids: Vec<String>,
    pub project_ids: Vec<i64>,
}
