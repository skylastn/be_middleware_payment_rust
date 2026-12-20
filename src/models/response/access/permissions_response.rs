//! `Permissions`: the resolved permissions of one user, keyed by resource.

use std::collections::HashMap;

use crate::enums::AccessResource;
use crate::models::response::access::Permission;

/// The resolved permissions of one user, keyed by resource.
#[derive(Debug, Clone, Default)]
pub struct Permissions {
    map: HashMap<AccessResource, Permission>,
}

impl Permissions {
    /// Build the map from the resolved permissions.
    pub fn new(map: HashMap<AccessResource, Permission>) -> Self {
        Self { map }
    }

    pub fn get(&self, resource: AccessResource) -> Option<&Permission> {
        self.map.get(&resource)
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }
}
