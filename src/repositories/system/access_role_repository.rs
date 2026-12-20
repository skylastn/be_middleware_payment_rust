//! Access roles, their permissions, and permission targets
//! (`AccessRoleRepository`, `AccessRolePermissionRepository`).

use crate::models::request::access::PermissionEntry;
use crate::models::{AccessRole, AccessRolePermission, AccessRolePermissionTarget, User};

pub struct AccessRoleRepository;

impl AccessRoleRepository {
    /// The roles page: newest first, optionally filtered by text.
    pub async fn paginated(
        search: Option<&str>,
        per_page: u64,
        page: u64,
    ) -> laravel::Result<(u64, Vec<AccessRole>)> {
        let mut query = AccessRole::query();
        if let Some(search) = search.filter(|search| !search.is_empty()) {
            let pattern = format!("%{search}%");
            query = query.filter(AccessRole::name.like(&pattern) | AccessRole::key.like(&pattern));
        }

        let total = query.clone().count().await?;
        let rows = query
            .order_by(AccessRole::id.desc())
            .offset((page.max(1) - 1) * per_page)
            .limit(per_page)
            .get()
            .await?;

        Ok((total, rows))
    }

    /// The roles a user may be assigned: active only.
    pub async fn active() -> laravel::Result<Vec<AccessRole>> {
        AccessRole::query().filter(AccessRole::is_active.eq(true)).get().await
    }

    pub async fn find(id: i64) -> laravel::Result<Option<AccessRole>> {
        AccessRole::find(id).await
    }

    /// Whether a role uses this key, ignoring `except_id`.
    pub async fn key_taken(key: &str, except_id: Option<i64>) -> laravel::Result<bool> {
        Ok(AccessRole::query()
            .filter(AccessRole::key.eq(key))
            .get()
            .await?
            .into_iter()
            .any(|role| Some(role.id) != except_id))
    }

    /// How many users are assigned to a role.
    pub async fn users_count(role_id: i64) -> laravel::Result<u64> {
        User::query()
            .filter(User::access_role_id.eq(role_id))
            .count()
            .await
    }

    /// A role's permissions, oldest first.
    pub async fn permissions(role_id: i64) -> laravel::Result<Vec<AccessRolePermission>> {
        AccessRolePermission::query()
            .filter(AccessRolePermission::access_role_id.eq(role_id))
            .get()
            .await
    }

    /// The repository and project targets of one permission.
    pub async fn targets(permission_id: i64) -> laravel::Result<Vec<AccessRolePermissionTarget>> {
        AccessRolePermissionTarget::query()
            .filter(AccessRolePermissionTarget::access_role_permission_id.eq(permission_id))
            .get()
            .await
    }

    /// Replace a role's permission set with the given entries.
    ///
    /// The old permissions and their targets are removed first, so the set
    /// always matches the request exactly.
    pub async fn sync_permissions(
        role_id: i64,
        permissions: &[PermissionEntry],
    ) -> laravel::Result<()> {
        for permission in Self::permissions(role_id).await? {
            AccessRolePermissionTarget::query()
                .filter(AccessRolePermissionTarget::access_role_permission_id.eq(permission.id))
                .delete()
                .await?;
        }
        AccessRolePermission::query()
            .filter(AccessRolePermission::access_role_id.eq(role_id))
            .delete()
            .await?;

        for entry in permissions {
            let created = AccessRolePermission::query()
                .create()
                .access_role_id(role_id)
                .resource(entry.resource)
                .scope(entry.scope)
                .can_write(entry.can_write)
                .await?;

            for repository_id in &entry.repository_ids {
                AccessRolePermissionTarget::query()
                    .create()
                    .access_role_permission_id(created.id)
                    .payment_repository_id(repository_id.clone())
                    .await?;
            }
            for project_id in &entry.project_ids {
                AccessRolePermissionTarget::query()
                    .create()
                    .access_role_permission_id(created.id)
                    .project_id(*project_id)
                    .await?;
            }
        }

        Ok(())
    }
}
