//! Helpers shared by the admin controllers: pagination, query parsing, the
//! failure envelopes, and resource lookups.

use laravel::http::{Request, Response};
use laravel::prelude::*;

use crate::models::{PaymentCategory, PaymentMethod};
use crate::services::PaymentDiscoveryService;
use crate::support::ApiResponse;

/// `GET /api/admin/payment-categories`
/// `POST /api/admin/payment-categories/create`
/// `PUT /api/admin/payment-categories/{id}`
/// `DELETE /api/admin/payment-categories/{id}`
/// `GET /api/admin/payment-methods`
/// `POST /api/admin/payment-methods/create`
/// `PUT /api/admin/payment-methods/{id}`
/// `PATCH|POST /api/admin/payment-methods/{id}/toggle`
/// `DELETE /api/admin/payment-methods/{id}`
/// Check the foreign keys the request names, as the `exists` rules do.
/// Load a method's relations and build its API payload.
pub(crate) async fn find_category(id: &str) -> Option<PaymentCategory> {
    let id: i64 = id.parse().ok()?;

    PaymentCategory::find(id).await.ok().flatten()
}

pub(crate) async fn find_method(id: &str) -> Option<PaymentMethod> {
    let id: i64 = id.parse().ok()?;

    PaymentMethod::find(id).await.ok().flatten()
}

/// Bump both discovery cache versions after a write.
pub(crate) async fn invalidate_caches() {
    PaymentDiscoveryService::invalidate_category_cache().await;
    PaymentDiscoveryService::invalidate_method_cache().await;
}

pub(crate) fn per_page(request: &Request, default: u64) -> u64 {
    crate::support::PaginationHelper::per_page(
        query(request, "per_page").or_else(|| query(request, "perPage")).as_deref(),
        default,
        crate::support::pagination_helper::MAX_PER_PAGE,
    )
}

pub(crate) fn page(request: &Request) -> u64 {
    query(request, "page").and_then(|page| page.parse().ok()).unwrap_or(1).max(1)
}

pub(crate) fn query(request: &Request, name: &str) -> Option<String> {
    let query = request.uri().query()?;

    url::form_urlencoded::parse(query.as_bytes())
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.into_owned())
}

pub(crate) fn failed(message: &str) -> Response {
    tracing::error!(code = 400, message, "Admin API request failed");
    ApiResponse::failed_simple(serde_json::json!(message), message, 400).into_response()
}

pub(crate) fn validation_failed() -> Response {
    ApiResponse::failed_simple(
        serde_json::json!("The given data was invalid."),
        "The given data was invalid.",
        422,
    )
    .into_response()
}

pub(crate) fn not_found(message: &str) -> Response {
    ApiResponse::failed_simple(serde_json::json!(message), message, 404).into_response()
}


/// A failure whose envelope carries `code`, still HTTP 400 as the PHP helper.
pub(crate) fn failed_with_code(message: &str, code: u16) -> Response {
    if code == 400 || code >= 500 {
        tracing::error!(code, message, "Admin API request failed");
    }
    ApiResponse::failed_simple(serde_json::json!(message), message, code).into_response()
}
