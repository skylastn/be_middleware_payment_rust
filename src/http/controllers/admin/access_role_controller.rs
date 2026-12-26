//! Access roles and their permissions (`AccessRoleController`).

use crate::models::response::access::{AccessRoleResponse, AccessRoleSummary, PermissionResponse};
use crate::models::response::user::UserAdminResponse;
use laravel::http::{Request, Response};
use crate::models::request::access::{PermissionRequest, SaveAccessRoleRequest};
use laravel::prelude::*;

use crate::http::controllers::admin::helpers::{self,  page, per_page, query, validation_failed};
use crate::enums::{AccessResource, AccessScope};
use crate::models::{AccessRole, AccessRolePermission, AccessRolePermissionTarget, User};
use crate::models::request::access::PermissionEntry;
use crate::repositories::system::access_role_repository::AccessRoleRepository;
use crate::support::ApiResponse;

pub async fn roles_index(request: Request) -> Response {
    let per_page = per_page(&request, 10);
    let page = page(&request);
    let search = query(&request, "search");

    match AccessRoleRepository::paginated(search.as_deref(), per_page, page).await {
        Ok((total, rows)) => {
            let mut payload = Vec::with_capacity(rows.len());
            for role in &rows {
                payload.push(role_payload(role).await);
            }

            ApiResponse::pagination(total, per_page, page, serde_json::json!(payload)).into_response()
        }
        Err(error) => helpers::failed_with_code(&error.to_string(), 400),
    }
}

pub async fn roles_options() -> Response {
    match AccessRoleRepository::active().await {
        Ok(roles) => {
            let payload: Vec<AccessRoleSummary> = roles
                .into_iter()
                .map(|role| AccessRoleSummary {
                    id: role.id,
                    name: role.name,
                    key: role.key,
                    is_active: role.is_active,
                })
                .collect();

            ApiResponse::success(serde_json::json!(payload), "Success", 200).into_response()
        }
        Err(error) => helpers::failed_with_code(&error.to_string(), 400),
    }
}

pub async fn roles_show(Params(id): Params<String>) -> Response {
    let Some(role) = find_role(&id).await else {
        return helpers::failed_with_code("Access Role Not Found", 404);
    };

    ApiResponse::success(serde_json::json!(role_payload(&role).await), "Success", 200).into_response()
}

pub async fn roles_store(request: Request) -> Response {
    let Ok(input) = request.validate::<SaveAccessRoleRequest>().await else {
        return validation_failed();
    };

    if key_taken(&input.key, None).await {
        return validation_failed();
    }

    // The role and its permissions commit together, as the PHP controller.
    let connection = match laravel::db::default_connection() {
        Ok(connection) => connection,
        Err(error) => return helpers::failed_with_code(&error.to_string(), 400),
    };
    let permissions = read_permissions(&request);
    let created = connection
        .transaction(async |_connection| {
            let role = AccessRole::query()
                .create()
                .name(input.name)
                .key(input.key)
                .description(input.description)
                .is_active(input.is_active.unwrap_or(true))
                .await?;

            sync_permissions(role.id, &permissions).await?;

            Ok(role)
        })
        .await;
    let role = match created {
        Ok(role) => role,
        Err(error) => return helpers::failed_with_code(&error.to_string(), 400),
    };

    let role = find_role(&role.id.to_string()).await.unwrap_or(role);
    ApiResponse::success(serde_json::json!(role_payload(&role).await), "Success Create Access Role", 201)
        .into_response()
}

pub async fn roles_update(Params(id): Params<String>, request: Request) -> Response {
    let Ok(input) = request.validate::<SaveAccessRoleRequest>().await else {
        return validation_failed();
    };

    let Some(role) = find_role(&id).await else {
        return helpers::failed_with_code("Access Role Not Found", 404);
    };
    let role_id = role.id;

    if key_taken(&input.key, Some(role_id)).await {
        return validation_failed();
    }

    let is_active = input.is_active.unwrap_or(role.is_active);
    let mut role = role;
    let permissions = read_permissions_optional(&request);

    // The role and its permissions commit together, as the PHP controller.
    let connection = match laravel::db::default_connection() {
        Ok(connection) => connection,
        Err(error) => return helpers::failed_with_code(&error.to_string(), 400),
    };
    let updated = connection
        .transaction(async |_connection| {
            role.update()
                .name(input.name)
                .key(input.key)
                .description(input.description)
                .is_active(is_active)
                .await?;

            if let Some(permissions) = permissions {
                sync_permissions(role_id, &permissions).await?;
            }

            Ok(())
        })
        .await;
    if let Err(error) = updated {
        return helpers::failed_with_code(&error.to_string(), 400);
    }

    let role = find_role(&role_id.to_string()).await.unwrap_or(role);
    ApiResponse::success(serde_json::json!(role_payload(&role).await), "Success Update Access Role", 200)
        .into_response()
}

pub async fn roles_delete(Params(id): Params<String>) -> Response {
    let Some(role) = find_role(&id).await else {
        return helpers::failed_with_code("Access Role Not Found", 404);
    };

    // A role in use cannot be deleted: its users would lose their access.
    let assigned = AccessRoleRepository::users_count(role.id).await.unwrap_or(0);
    if assigned > 0 {
        return helpers::failed_with_code("Access Role is still assigned to users", 400);
    }

    match role.delete().await {
        Ok(()) => ApiResponse::success(serde_json::json!(null), "Success Delete Access Role", 200).into_response(),
        Err(error) => helpers::failed_with_code(&error.to_string(), 400),
    }
}









/// The `permissions` array of a body, empty when absent or invalid.
fn read_permissions(request: &Request) -> Vec<PermissionRequest> {
    read_permissions_optional(request).unwrap_or_default()
}

/// The `permissions` array of a body, `None` when the field is absent.
fn read_permissions_optional(request: &Request) -> Option<Vec<PermissionRequest>> {
    let body: serde_json::Value = request.json().ok()?;
    let entries = body.get("permissions")?.as_array()?;

    let parsed: Vec<PermissionRequest> = entries
        .iter()
        .filter_map(|entry| serde_json::from_value(entry.clone()).ok())
        .collect();

    Some(parsed)
}

/// Replace a role's permissions with the given set.
async fn sync_permissions(role_id: i64, permissions: &[PermissionRequest]) -> laravel::Result<()> {
    // Unknown resource or scope names are skipped, as the PHP validation would
    // have rejected them before they reached the service.
    let entries: Vec<PermissionEntry> = permissions
        .iter()
        .filter_map(|permission| {
            let resource = AccessResource::from_name(&permission.resource)?;
            let scope = AccessScope::from_name(&permission.scope)?;

            Some(PermissionEntry {
                resource,
                scope,
                can_write: permission.can_write,
                repository_ids: permission.payment_repository_ids.clone(),
                project_ids: permission.project_ids.clone(),
            })
        })
        .collect();

    AccessRoleRepository::sync_permissions(role_id, &entries).await
}

/// The user payload, with its access role summary.
pub(crate) async fn user_payload(user: &User) -> UserAdminResponse {
    let access_role = match user.access_role_id {
        Some(role_id) => AccessRole::find(role_id)
            .await
            .ok()
            .flatten()
            .map(|role| AccessRoleSummary {
                id: role.id,
                name: role.name,
                key: role.key,
                is_active: role.is_active,
            }),
        None => None,
    };

    UserAdminResponse {
        id: user.id,
        name: user.name.clone(),
        email: user.email.clone(),
        role: user.role.as_str().to_owned(),
        access_role_id: user.access_role_id,
        access_role,
        access: None,
        created_at: user.created_at.map(crate::support::FormatHelper::format_timestamp),
        updated_at: user.updated_at.map(crate::support::FormatHelper::format_timestamp),
    }
}

/// The role payload, with its permissions and their targets.
async fn role_payload(role: &AccessRole) -> AccessRoleResponse {
    let permissions = AccessRolePermission::query()
        .filter(AccessRolePermission::access_role_id.eq(role.id))
        .get()
        .await
        .unwrap_or_default();

    let mut entries = Vec::with_capacity(permissions.len());
    for permission in &permissions {
        let targets = AccessRolePermissionTarget::query()
            .filter(AccessRolePermissionTarget::access_role_permission_id.eq(permission.id))
            .get()
            .await
            .unwrap_or_default();

        entries.push(PermissionResponse {
            resource: permission.resource.as_str().to_owned(),
            resource_label: permission.resource.label().to_owned(),
            scope: permission.scope.as_str().to_owned(),
            can_write: permission.can_write,
            payment_repository_ids: targets.iter().filter_map(|target| target.payment_repository_id.clone()).collect(),
            project_ids: targets.iter().filter_map(|target| target.project_id).collect(),
        });
    }

    AccessRoleResponse {
        id: role.id,
        name: role.name.clone(),
        key: role.key.clone(),
        description: role.description.clone(),
        is_active: role.is_active,
        permissions: entries,
        created_at: role.created_at.map(crate::support::FormatHelper::format_timestamp),
        updated_at: role.updated_at.map(crate::support::FormatHelper::format_timestamp),
    }
}


/// Whether another role already uses the key.
async fn key_taken(key: &str, except_id: Option<i64>) -> bool {
    AccessRole::query()
        .filter(AccessRole::key.eq(key))
        .get()
        .await
        .unwrap_or_default()
        .into_iter()
        .any(|role| Some(role.id) != except_id)
}


async fn find_role(id: &str) -> Option<AccessRole> {
    let id: i64 = id.parse().ok()?;

    AccessRoleRepository::find(id).await.ok().flatten()
}

