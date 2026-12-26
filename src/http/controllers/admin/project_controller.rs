//! Projects in the backoffice (`ProjectController`).

use crate::models::request::project::SaveProjectRequest;
use crate::models::response::project::ProjectResponse;
use crate::models::Project;
use laravel::http::{Request, Response};
use laravel::prelude::*;

use crate::enums::ProjectSlug;
use crate::http::controllers::admin::helpers::{
    failed, not_found, page, per_page, query, validation_failed,
};
use crate::repositories::system::project_repository::ProjectRepository;
use crate::services::AccessService;
use crate::support::ApiResponse;

pub async fn index(request: Request) -> Response {
    let per_page = per_page(&request, 10);
    let page = page(&request);
    let search = query(&request, "search");
    let slug = query(&request, "slug");

    let include_credentials = request
        .user::<crate::models::User>()
        .await
        .ok()
        .flatten()
        .is_some_and(|user| user.is_admin());

    let allowed = match request.user::<crate::models::User>().await {
        Ok(user) => AccessService::allowed_project_ids(user.as_ref()).await,
        Err(error) => return failed(&error.to_string()),
    };
    let allowed = match allowed {
        Ok(allowed) => allowed,
        Err(error) => return failed(&error.to_string()),
    };

    match ProjectRepository::paginated(search.as_deref(), slug.as_deref(), allowed, per_page, page).await {
        Ok((total, rows)) => ApiResponse::pagination(
            total,
            per_page,
            page,
            serde_json::json!(rows
                .iter()
                .map(|project| ProjectResponse::new(project, include_credentials))
                .collect::<Vec<_>>()),
        )
        .into_response(),
        Err(error) => failed(&error.to_string()),
    }
}

pub async fn show(Params(id): Params<String>, request: Request) -> Response {
    let Some(project_id) = id.parse::<i64>().ok() else {
        return not_found("Project not found");
    };

    let allowed = match request.user::<crate::models::User>().await {
        Ok(user) => AccessService::can_access_project(user.as_ref(), project_id).await,
        Err(_) => Ok(false),
    };
    if !allowed.unwrap_or(false) {
        return not_found("Project not found");
    }

    let Some(project) = ProjectRepository::find(project_id).await.ok().flatten() else {
        return not_found("Project not found");
    };

    let include_credentials = request
        .user::<crate::models::User>()
        .await
        .ok()
        .flatten()
        .is_some_and(|user| user.is_admin());

    ApiResponse::success(
        serde_json::json!(ProjectResponse::new(&project, include_credentials)),
        "Success",
        200,
    )
    .into_response()
}




/// `POST /api/admin/projects/create`
///
/// Credentials (`key`, `secure`, `value`) are generated here, never taken
/// from the request, and the project's own log table is created with it.
pub async fn store(request: Request) -> Response {
    let Ok(input) = request.validate::<SaveProjectRequest>().await else {
        return validation_failed();
    };

    let Some(slug) = valid_slug(&input.slug) else {
        return invalid_slug();
    };

    let connection = match laravel::db::default_connection() {
        Ok(connection) => connection,
        Err(error) => return failed(&error.to_string()),
    };
    let created = connection
        .transaction(async |_connection| {
            let project = Project::query()
                .create()
                .name(input.name)
                .r#type(input.r#type)
                .slug(slug.as_str())
                .key(crate::support::FormatHelper::random_string(10))
                .secure(crate::support::FormatHelper::random_string(20))
                .callback(input.callback)
                .value(crate::support::FormatHelper::random_string(60))
                .await?;

            crate::http::controllers::admin::project_log_controller::ensure_log_table(project.id).await?;

            Ok(project)
        })
        .await;

    let project = match created {
        Ok(project) => project,
        Err(error) => return failed(&error.to_string()),
    };

    ApiResponse::success(
        serde_json::json!(ProjectResponse::new(&project, true)),
        "Success Create Project",
        200,
    )
    .into_response()
}

/// `PUT /api/admin/projects/{id}`
///
/// Credentials are never accepted from the request: `key`, `secure` and
/// `value` stay as they are, as the PHP service only writes the four form
/// fields. The token cache entry for the current credentials is forgotten.
pub async fn update(Params(id): Params<String>, request: Request) -> Response {
    let Some(project_id) = id.parse::<i64>().ok() else {
        return not_found("Project not found");
    };
    let Ok(input) = request.validate::<SaveProjectRequest>().await else {
        return validation_failed();
    };

    let Some(slug) = valid_slug(&input.slug) else {
        return invalid_slug();
    };

    let Some(project) = ProjectRepository::find(project_id).await.ok().flatten() else {
        return not_found("Project not found");
    };
    let old_value = project.value.clone();

    let connection = match laravel::db::default_connection() {
        Ok(connection) => connection,
        Err(error) => return failed(&error.to_string()),
    };
    let mut project = project;
    let updated = connection
        .transaction(async |_connection| {
            project
                .update()
                .name(input.name)
                .r#type(input.r#type)
                .slug(slug.as_str())
                .callback(input.callback)
                .await
        })
        .await;

    if let Err(error) = updated {
        return failed(&error.to_string());
    }

    forget_project_token_cache(&old_value).await;

    let project = ProjectRepository::find(project_id)
        .await
        .ok()
        .flatten()
        .unwrap_or(project);

    ApiResponse::success(
        serde_json::json!(ProjectResponse::new(&project, true)),
        "Success",
        200,
    )
    .into_response()
}

/// `DELETE /api/admin/projects/{id}`
pub async fn destroy(Params(id): Params<String>) -> Response {
    let Some(project_id) = id.parse::<i64>().ok() else {
        return not_found("Project not found");
    };
    let Some(project) = ProjectRepository::find(project_id).await.ok().flatten() else {
        return not_found("Project not found");
    };
    let value = project.value.clone();
    let deleted_payload = serde_json::json!({
        "id": project.id,
        "name": project.name,
        "type": project.r#type,
        "slug": project.slug,
        "callback": project.callback,
        "key": project.key,
        "secure": project.secure,
        "value": project.value,
        "created_at": project.created_at.map(crate::support::FormatHelper::format_timestamp),
        "updated_at": project.updated_at.map(crate::support::FormatHelper::format_timestamp),
    });

    let connection = match laravel::db::default_connection() {
        Ok(connection) => connection,
        Err(error) => return failed(&error.to_string()),
    };
    let deleted = connection
        .transaction(async |_connection| project.delete().await)
        .await;

    match deleted {
        Ok(_) => {
            forget_project_token_cache(&value).await;

            ApiResponse::success(deleted_payload, "Success", 200).into_response()
        }
        Err(error) => failed(&error.to_string()),
    }
}

/// The slug must be one of the gateways; PHP validates it with `Rule::in`.
/// Unlike `ProjectSlug::from_name`, an unknown value is not turned into
/// Duitku here.
fn valid_slug(value: &str) -> Option<ProjectSlug> {
    ProjectSlug::values().iter().find(|slug| **slug == value).map(|slug| ProjectSlug::from_name(slug))
}

fn invalid_slug() -> Response {
    ApiResponse::failed_simple(
        serde_json::json!("The given data was invalid."),
        "The given data was invalid.",
        422,
    )
    .into_response()
}

/// Drop the project-token cache entry PHP's middleware reads
/// (`project:token:{sha256(value)}`).
///
/// Laravel's Redis facade adds `REDIS_PREFIX` to the key; `RedisService::delete`
/// prefixes it the same way.
async fn forget_project_token_cache(value: &str) {
    if value.is_empty() {
        return;
    }

    use sha2::{Digest, Sha256};

    let digest = hex::encode(Sha256::digest(value.as_bytes()));
    let php_key = format!("project:token:{digest}");
    let rust_key = format!("rust:project:token:{digest}");

    let _ = crate::services::RedisService::delete(&[php_key.as_str(), rust_key.as_str()]).await;
    // PHP also clears the default cache store; with a file cache that is a
    // different store, so the Redis entry is the one that matters here.
}

/// Whether the signed-in user may see this project.
pub(crate) async fn project_accessible(request: &Request, project_id: i64) -> bool {
    match request.user::<crate::models::User>().await {
        Ok(user) => AccessService::can_access_project(user.as_ref(), project_id)
            .await
            .unwrap_or(false),
        Err(_) => false,
    }
}
