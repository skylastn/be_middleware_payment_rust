//! Branding settings endpoints (public read + admin management).

use laravel::http::{Request, Response};
use laravel::prelude::*;

use crate::http::controllers::admin::helpers::{failed, validation_failed};
use crate::services::system::branding_service::{BrandingService, BrandingUpdateInput};
use crate::support::ApiResponse;

/// `GET /api/branding` (unauthenticated, used before login if needed).
pub async fn public_show() -> Response {
    let branding = BrandingService::get().await;
    ApiResponse::success(serde_json::json!(branding), "Success", 200).into_response()
}

/// `GET /api/admin/branding` (admin-only).
pub async fn show() -> Response {
    let branding = BrandingService::get().await;
    ApiResponse::success(serde_json::json!(branding), "Success", 200).into_response()
}

/// `POST|PUT /api/admin/branding` (admin-only).
pub async fn update(request: Request) -> Response {
    let Ok(raw) = request.json::<serde_json::Value>() else {
        return validation_failed();
    };
    let Ok(input) = serde_json::from_value::<BrandingUpdateInput>(raw) else {
        return validation_failed();
    };

    match BrandingService::update(input).await {
        Ok(branding) => ApiResponse::success(
            serde_json::json!(branding),
            "Branding settings updated",
            200,
        )
        .into_response(),
        Err(message) => failed(&message),
    }
}

/// `DELETE /api/admin/branding/reset` (admin-only).
pub async fn reset() -> Response {
    match BrandingService::reset().await {
        Ok(branding) => ApiResponse::success(
            serde_json::json!(branding),
            "Branding settings reset to default",
            200,
        )
        .into_response(),
        Err(message) => failed(&message),
    }
}
