//! Repository-scoped permissions (`App\Services\System\AccessService`).
//!
//! Admins bypass every check. Other users get their permissions from a
//! single access sub-role, and each permission may be scoped to specific
//! payment repositories or projects.
//!
//! Nothing outside this module reads `access_role_permissions` directly.

use std::collections::HashMap;

use crate::enums::AccessResource;
use crate::models::response::access::{Permission, Permissions};
use crate::models::{AccessRolePermission, AccessRolePermissionTarget, User};

pub struct AccessService;

impl AccessService {
    /// Every permission of the user's access role, keyed by resource.
    ///
    /// An admin has no explicit permissions and is handled by
    /// [`AccessService::can_read`] and friends, which always allow them.
    pub async fn permissions_for(user: Option<&User>) -> laravel::Result<Permissions> {
        let Some(user) = user else {
            return Ok(Permissions::default());
        };
        if user.is_admin() || !user.has_access_role() {
            return Ok(Permissions::default());
        }
        let Some(role_id) = user.access_role_id else {
            return Ok(Permissions::default());
        };

        let permissions = AccessRolePermission::query()
            .filter(AccessRolePermission::access_role_id.eq(role_id))
            .get()
            .await?;

        let mut map = HashMap::new();
        for permission in permissions {
            let targets = AccessRolePermissionTarget::query()
                .filter(AccessRolePermissionTarget::access_role_permission_id.eq(permission.id))
                .get()
                .await?;

            let repository_ids = targets
                .iter()
                .filter_map(|target| target.payment_repository_id.clone())
                .collect();
            let project_ids = targets.iter().filter_map(|target| target.project_id).collect();

            map.insert(
                permission.resource,
                Permission {
                    scope: permission.scope,
                    can_write: permission.can_write,
                    repository_ids,
                    project_ids,
                },
            );
        }

        Ok(Permissions::new(map))
    }

    /// Whether the user may read the resource.
    pub async fn can_read(user: Option<&User>, resource: AccessResource) -> laravel::Result<bool> {
        if user.is_some_and(User::is_admin) {
            return Ok(true);
        }

        let permissions = Self::permissions_for(user).await?;

        Ok(permissions
            .get(resource)
            .is_some_and(|permission| !permission.scope.is_none()))
    }

    /// Whether the user may write the resource.
    pub async fn can_write(user: Option<&User>, resource: AccessResource) -> laravel::Result<bool> {
        if user.is_some_and(User::is_admin) {
            return Ok(true);
        }

        let permissions = Self::permissions_for(user).await?;

        Ok(permissions
            .get(resource)
            .is_some_and(|permission| !permission.scope.is_none() && permission.can_write))
    }

    /// Repository ids the user may see. `None` means unrestricted.
    pub async fn allowed_repository_ids(user: Option<&User>) -> laravel::Result<Option<Vec<String>>> {
        Self::allowed_ids(user, AccessResource::Repository, |permission| {
            permission.repository_ids.clone()
        })
        .await
    }

    /// Project ids the user may see. `None` means unrestricted.
    pub async fn allowed_project_ids(user: Option<&User>) -> laravel::Result<Option<Vec<i64>>> {
        Self::allowed_ids(user, AccessResource::Project, |permission| {
            permission.project_ids.clone()
        })
        .await
    }

    /// Repository ids used to scope order queries.
    ///
    /// Orders follow the order permission's own targets when it has any, and
    /// otherwise fall back to the repository grant.
    pub async fn allowed_order_repository_ids(user: Option<&User>) -> laravel::Result<Option<Vec<String>>> {
        match user {
            None => return Ok(None),
            Some(user) if user.is_admin() => return Ok(None),
            Some(_) => {}
        }

        let permissions = Self::permissions_for(user).await?;
        let Some(permission) = permissions.get(AccessResource::Order) else {
            return Ok(Some(Vec::new()));
        };

        if permission.scope.is_none() {
            return Ok(Some(Vec::new()));
        }
        if permission.scope.is_all() {
            return Ok(None);
        }
        if !permission.repository_ids.is_empty() {
            return Ok(Some(permission.repository_ids.clone()));
        }

        Self::allowed_repository_ids(user).await
    }

    /// Whether the user may see the given payment repository.
    pub async fn can_access_repository(user: Option<&User>, repository_id: &str) -> laravel::Result<bool> {
        Ok(Self::allowed_repository_ids(user)
            .await?
            .is_none_or(|allowed| allowed.iter().any(|id| id == repository_id)))
    }

    /// Whether the user may see orders of the given payment repository.
    pub async fn can_access_order_repository(user: Option<&User>, repository_id: &str) -> laravel::Result<bool> {
        Ok(Self::allowed_order_repository_ids(user)
            .await?
            .is_none_or(|allowed| allowed.iter().any(|id| id == repository_id)))
    }

    /// Whether the user may see the given project.
    pub async fn can_access_project(user: Option<&User>, project_id: i64) -> laravel::Result<bool> {
        Ok(Self::allowed_project_ids(user)
            .await?
            .is_none_or(|allowed| allowed.contains(&project_id)))
    }

    /// The shared implementation of the id-scoped lookups.
    async fn allowed_ids<T>(
        user: Option<&User>,
        resource: AccessResource,
        extract: impl Fn(&Permission) -> Vec<T>,
    ) -> laravel::Result<Option<Vec<T>>> {
        match user {
            None => return Ok(None),
            Some(user) if user.is_admin() => return Ok(None),
            Some(_) => {}
        }

        let permissions = Self::permissions_for(user).await?;
        let Some(permission) = permissions.get(resource) else {
            return Ok(Some(Vec::new()));
        };

        if permission.scope.is_none() {
            return Ok(Some(Vec::new()));
        }
        if permission.scope.is_all() {
            return Ok(None);
        }

        Ok(Some(extract(permission)))
    }
}
