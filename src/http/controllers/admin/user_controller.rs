//! Users in the backoffice (`UserController`).


use laravel::http::{Request, Response};
use crate::models::request::user::SaveUserRequest;
use laravel::prelude::*;

use crate::http::controllers::admin::helpers::{page, per_page, query, validation_failed};
use crate::enums::UserRole;
use crate::repositories::system::user_repository::UserRepository;
use crate::http::controllers::admin::access_role_controller::user_payload;
use crate::http::controllers::admin::helpers::failed_with_code as failed;
use crate::models::{AccessRole,   User};
use crate::support::ApiResponse;

pub async fn users_index(request: Request) -> Response {
    let per_page = per_page(&request, 10);
    let page = page(&request);
    let search = query(&request, "search");
    let role = query(&request, "role");

    let role = role
        .as_deref()
        .filter(|role| !role.is_empty())
        .and_then(UserRole::from_name);

    match UserRepository::paginated(search.as_deref(), role, per_page, page).await {
        Ok((total, rows)) => {
            let mut payload = Vec::with_capacity(rows.len());
            for user in &rows {
                payload.push(user_payload(user).await);
            }

            ApiResponse::pagination(total, per_page, page, serde_json::json!(payload)).into_response()
        }
        Err(error) => failed(&error.to_string(), 400),
    }
}

pub async fn users_show(Params(id): Params<String>) -> Response {
    let Some(user) = find_user(&id).await else {
        return failed("User Not Found", 404);
    };

    ApiResponse::success(serde_json::json!(user_payload(&user).await), "Success", 200).into_response()
}

pub async fn users_store(request: Request) -> Response {
    let Ok(input) = request.validate::<SaveUserRequest>().await else {
        return validation_failed();
    };

    let Some(password) = input.password.as_deref().filter(|password| password.len() >= 8) else {
        return validation_failed();
    };

    if email_taken(&input.email, None).await {
        return validation_failed();
    }

    let role = input
        .role
        .as_deref()
        .and_then(UserRole::from_name)
        .unwrap_or(UserRole::User);

    if let Some(access_role_id) = input.access_role_id
        && AccessRole::find(access_role_id).await.ok().flatten().is_none()
    {
        return validation_failed();
    }

    let hash = match laravel::hash::make(password).await {
        Ok(hash) => hash,
        Err(error) => return failed(&error.to_string(), 400),
    };

    // The user row is written inside a transaction, as the PHP controller.
    let connection = match laravel::db::default_connection() {
        Ok(connection) => connection,
        Err(error) => return failed(&error.to_string(), 400),
    };
    let created = connection
        .transaction(async |_connection| {
            User::query()
                .create()
                .name(input.name)
                .email(input.email)
                .password(hash.as_str())
                .role(role)
                .access_role_id(input.access_role_id)
                .await
        })
        .await;

    match created {
        Ok(user) => {
            let user = User::find(user.id).await.ok().flatten().unwrap_or(user);
            ApiResponse::success(serde_json::json!(user_payload(&user).await), "Success Create User", 201)
                .into_response()
        }
        Err(error) => failed(&error.to_string(), 400),
    }
}

pub async fn users_update(Params(id): Params<String>, request: Request) -> Response {
    let Ok(input) = request.validate::<SaveUserRequest>().await else {
        return validation_failed();
    };

    let Some(user) = find_user(&id).await else {
        return failed("User Not Found", 404);
    };
    let user_id = user.id;

    if email_taken(&input.email, Some(user_id)).await {
        return validation_failed();
    }

    let role = input
        .role
        .as_deref()
        .and_then(UserRole::from_name)
        .unwrap_or(user.role);
    let access_role_id = if role == UserRole::Admin {
        None
    } else {
        input.access_role_id
    };

    let password = match input.password.as_deref().filter(|password| !password.is_empty()) {
        Some(password) => match laravel::hash::make(password).await {
            Ok(hash) => Some(hash),
            Err(error) => return failed(&error.to_string(), 400),
        },
        None => None,
    };

    let mut user = user;
    let mut update = user.update();
    update = update
        .name(input.name)
        .email(input.email)
        .role(role)
        .access_role_id(access_role_id);
    if let Some(password) = password {
        update = update.password(password.as_str());
    }

    // The row is written inside a transaction, as the PHP controller.
    let connection = match laravel::db::default_connection() {
        Ok(connection) => connection,
        Err(error) => return failed(&error.to_string(), 400),
    };
    let updated = connection
        .transaction(async |_connection| update.await)
        .await;

    match updated {
        Ok(()) => {
            let user = User::find(user_id).await.ok().flatten().unwrap_or(user);
            ApiResponse::success(serde_json::json!(user_payload(&user).await), "Success Update User", 200)
                .into_response()
        }
        Err(error) => failed(&error.to_string(), 400),
    }
}

pub async fn users_delete(Params(id): Params<String>, request: Request) -> Response {
    let Some(user) = find_user(&id).await else {
        return failed("User Not Found", 404);
    };

    let current = request.user::<User>().await.ok().flatten();
    if current.as_ref().is_some_and(|current| current.id == user.id) {
        return failed("You cannot delete your own account", 400);
    }

    // Revoke the user's tokens, then delete the account, in one transaction:
    // a failure must not leave tokens revoked for an account still present.
    let connection = match laravel::db::default_connection() {
        Ok(connection) => connection,
        Err(error) => return failed(&error.to_string(), 400),
    };
    let deleted = connection
        .transaction(async |_connection| {
            laravel::db::table("personal_access_tokens")
                .filter(laravel::db::col("tokenable_id").eq(user.id))
                .delete()
                .await?;

            user.delete().await
        })
        .await;

    match deleted {
        Ok(()) => ApiResponse::success(serde_json::json!(null), "Success Delete User", 200).into_response(),
        Err(error) => failed(&error.to_string(), 400),
    }
}


async fn find_user(id: &str) -> Option<User> {
    let id: i64 = id.parse().ok()?;

    User::find(id).await.ok().flatten()
}


/// Whether another user already uses the address.
async fn email_taken(email: &str, except_id: Option<i64>) -> bool {
    User::query()
        .filter(User::email.eq(email))
        .get()
        .await
        .unwrap_or_default()
        .into_iter()
        .any(|user| Some(user.id) != except_id)
}


/// `GET /api/user`
///
/// The signed-in account, as Sanctum's built-in route returns it.
pub async fn current_user(request: Request) -> Response {
    match request.user::<User>().await {
        Ok(Some(user)) => ApiResponse::success(serde_json::json!(user_payload(&user).await), "Success", 200)
            .into_response(),
        Ok(None) => ApiResponse::unauthorized(serde_json::json!("Unauthenticated"), "Unauthenticated", 401)
            .into_response(),
        Err(error) => failed(&error.to_string(), 400),
    }
}
