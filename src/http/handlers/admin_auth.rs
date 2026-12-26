//! Backoffice authentication endpoints (`AdminAuthController`).

use laravel::config::Section;
use crate::models::request::auth::{RequestOtpRequest, VerifyOtpRequest};
use crate::models::response::access::AccessRoleSummary;
use crate::models::response::user::UserAdminResponse;
use laravel::http::{Json, Request, Response};
use laravel::prelude::*;
use serde::Serialize;

use crate::config::services::Services;
use crate::models::User;
use crate::services::system::access_service::AccessService;
use crate::exceptions::AuthError;
use crate::services::system::admin_auth_service::AdminAuthService;
use crate::services::system::google_auth_service::{GoogleAuthService, login_error_redirect};
use crate::services::system::token_service::TokenService;
use crate::support::ApiResponse;





#[derive(Debug, Clone, Serialize)]
pub struct LoginResponse {
    pub token: String,
    pub user: UserAdminResponse,
    pub expires_at: String,
}

/// Request a login code by email.
pub async fn request_otp(settings: Section<Services>, request: Request) -> laravel::Result<Response> {
    let input: RequestOtpRequest = request.validate().await?;
    let expose = settings.otp_expose_code;

    match AdminAuthService::request_login_otp(&input.email, &settings, expose).await {
        Ok(otp) => {
            let mut body = serde_json::json!({
                "message": "A login code has been sent to your email.",
                "email": otp.email,
                "expires_at": otp.expires_at,
                "ttl_minutes": otp.ttl_minutes,
            });
            if let Some(code) = otp.code {
                body["code"] = serde_json::Value::String(code);
            }

            Ok(Json(body).into_response())
        }
        Err(error) => Ok(auth_error_response(error)),
    }
}

/// Verify the code and issue a backoffice token.
pub async fn verify_otp(settings: Section<Services>, request: Request) -> laravel::Result<Response> {
    let input: VerifyOtpRequest = request.validate().await?;

    match AdminAuthService::verify_login_otp(&input.email, &input.code, &settings).await {
        Ok(login) => {
            let user = user_payload(&login.user).await?;
            let cookie = laravel::cookie::Cookie::new("log_viewer_token", login.token.clone())
                .max_age(std::time::Duration::from_secs(login.ttl_minutes * 60))
                .path("/")
                .http_only(true)
                .same_site(laravel::cookie::SameSite::Lax)
                .secure(request.is_secure());

            Ok(Json(LoginResponse {
                token: login.token,
                user,
                expires_at: login.expires_at,
            })
            .with_cookie(cookie)
            .into_response())
        }
        Err(error) => Ok(auth_error_response(error)),
    }
}

/// The authenticated backoffice user.
pub async fn me(request: Request) -> laravel::Result<Response> {
    let user: Option<User> = request.user().await?;

    let payload = match user {
        Some(user) => Some(user_payload(&user).await?),
        None => None,
    };

    Ok(Json(serde_json::json!({ "user": payload })).into_response())
}

/// Revoke the current token.
pub async fn logout(request: Request) -> laravel::Result<Response> {
    if let Some(token) = request.bearer_token() {
        TokenService::revoke(token).await?;
    }

    Ok(Json(serde_json::json!({ "message": "Logged out." })).into_response())
}

/// `GET /api/auth/google/config` — tells the login screen whether Google Sign-In is enabled.
pub async fn google_config(settings: Section<Services>) -> Response {
    Json(serde_json::json!({
        "enabled": settings.google_enabled(),
    }))
    .into_response()
}

/// `GET /api/auth/google/redirect` — start OAuth 2.0 Authorization Code + PKCE flow.
pub async fn google_redirect(settings: Section<Services>) -> Response {
    let app_url = laravel::config().app.url.clone();
    match GoogleAuthService::begin_login(&settings, &app_url).await {
        Ok(url) => laravel::http::Redirect::to(url).into_response(),
        Err(error) => laravel::http::Redirect::to(login_error_redirect(&error.to_string())).into_response(),
    }
}

/// `GET /api/auth/google/callback` — verify Google response and redirect with a one-time exchange code.
pub async fn google_callback(settings: Section<Services>, request: Request) -> Response {
    let params: std::collections::HashMap<String, String> = request
        .uri()
        .query()
        .map(|query| url::form_urlencoded::parse(query.as_bytes()).into_owned().collect())
        .unwrap_or_default();

    if params.contains_key("error") {
        let message = params
            .get("error")
            .filter(|value| value.as_str() == "access_denied")
            .map(|_| "Google sign-in was cancelled.")
            .unwrap_or("Google sign-in failed. Please try again.");
        return laravel::http::Redirect::to(login_error_redirect(message)).into_response();
    }

    let code = params.get("code").map(String::as_str).unwrap_or("");
    let state = params.get("state").map(String::as_str).unwrap_or("");
    let app_url = laravel::config().app.url.clone();

    match GoogleAuthService::handle_callback(code, state, &settings, &app_url).await {
        Ok(exchange_code) => {
            let query = url::form_urlencoded::Serializer::new(String::new())
                .append_pair("google_code", &exchange_code)
                .finish();
            laravel::http::Redirect::to(format!("/login?{query}")).into_response()
        }
        Err(error) => laravel::http::Redirect::to(login_error_redirect(&error.to_string())).into_response(),
    }
}

/// `POST /api/auth/google/exchange` — exchange the single-use code for a Sanctum token + cookie.
pub async fn google_exchange(settings: Section<Services>, request: Request) -> laravel::Result<Response> {
    let Ok(raw) = request.json::<serde_json::Value>() else {
        return Ok(auth_error_response(AuthError::Validation("Invalid login code payload.".into())));
    };
    let code = raw.get("code").and_then(serde_json::Value::as_str).unwrap_or("");

    match GoogleAuthService::exchange_login_code(code, &settings).await {
        Ok(login) => {
            let user = user_payload(&login.user).await?;
            let cookie = laravel::cookie::Cookie::new("log_viewer_token", login.token.clone())
                .max_age(std::time::Duration::from_secs(login.ttl_minutes * 60))
                .path("/")
                .http_only(true)
                .same_site(laravel::cookie::SameSite::Lax)
                .secure(request.is_secure());

            Ok(Json(LoginResponse {
                token: login.token,
                user,
                expires_at: login.expires_at,
            })
            .with_cookie(cookie)
            .into_response())
        }
        Err(error) => Ok(auth_error_response(error)),
    }
}

/// Map a service error to the envelope the PHP app returns.
fn auth_error_response(error: AuthError) -> Response {
    let status = error.status();
    let message = error.to_string();

    ApiResponse::failed_simple(serde_json::json!(message), &message, status).into_response()
}

/// Serialize a user with its access sub-role and permission map.
pub async fn user_payload(user: &User) -> laravel::Result<UserAdminResponse> {
    let access_role = match user.access_role_id {
        Some(role_id) => crate::models::AccessRole::find(role_id).await?,
        None => None,
    };

    let access = if user.is_admin() {
        serde_json::json!({})
    } else {
        let permissions = AccessService::permissions_for(Some(user)).await?;
        let mut map = serde_json::Map::new();
        for resource in crate::enums::AccessResource::ALL {
            if let Some(permission) = permissions.get(resource) {
                map.insert(
                    resource.as_str().to_owned(),
                    serde_json::json!({
                        "resource": resource.as_str(),
                        "scope": permission.scope.as_str(),
                        "can_write": permission.can_write,
                        "repository_ids": permission.repository_ids,
                        "project_ids": permission.project_ids,
                    }),
                );
            }
        }
        serde_json::Value::Object(map)
    };

    Ok(UserAdminResponse {
        id: user.id,
        name: user.name.clone(),
        email: user.email.clone(),
        role: user.role.as_str().to_owned(),
        access_role_id: user.access_role_id,
        access_role: access_role.map(|role| AccessRoleSummary {
            id: role.id,
            name: role.name,
            key: role.key,
            is_active: role.is_active,
        }),
        access: Some(access),
        created_at: user.created_at.map(crate::support::FormatHelper::format_timestamp),
        updated_at: user.updated_at.map(crate::support::FormatHelper::format_timestamp),
    })
}
