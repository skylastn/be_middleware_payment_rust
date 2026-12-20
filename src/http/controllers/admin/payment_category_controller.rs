//! Payment categories in the backoffice (`PaymentController` category actions).

use laravel::http::{Request, Response};
use crate::models::request::payment::CreatePaymentCategoryRequest;
use laravel::prelude::*;

use crate::http::controllers::admin::helpers::{
    failed, find_category, invalidate_caches, not_found, page, per_page, query, validation_failed,
};
use crate::models::response::payment::PaymentCategoryResponse;
use crate::models::PaymentCategory;
use crate::repositories::payment::payment_category_repository::PaymentCategoryRepository;
use crate::support::ApiResponse;



/// `GET /api/admin/payment-categories`
pub async fn list_categories(request: Request) -> Response {
    let per_page = per_page(&request, 10);
    let page = page(&request);
    let search = query(&request, "search");

    match PaymentCategoryRepository::paginated(search.as_deref(), per_page, page).await {
        Ok((total, rows)) => ApiResponse::pagination(
            total,
            per_page,
            page,
            serde_json::json!(rows.into_iter().map(PaymentCategoryResponse::from).collect::<Vec<_>>()),
        )
        .into_response(),
        Err(error) => failed(&error.to_string()),
    }
}

/// `POST /api/admin/payment-categories/create`
pub async fn create_category(request: Request) -> Response {
    let Ok(input) = request.validate::<CreatePaymentCategoryRequest>().await else {
        return validation_failed();
    };

    match PaymentCategory::query()
        .create()
        .key(input.key)
        .title(input.title)
        .detail(input.detail.unwrap_or_default())
        .await
    {
        Ok(category) => {
            invalidate_caches().await;
            ApiResponse::success(
                serde_json::json!(PaymentCategoryResponse::from(category)),
                "Success Create Payment Category",
                201,
            )
            .into_response()
        }
        Err(error) => failed(&error.to_string()),
    }
}

/// `PUT /api/admin/payment-categories/{id}`
pub async fn update_category(Params(id): Params<String>, request: Request) -> Response {
    let Ok(input) = request.validate::<CreatePaymentCategoryRequest>().await else {
        return validation_failed();
    };

    let Some(category) = find_category(&id).await else {
        return not_found("Payment Category Not Found");
    };

    let mut category = category;
    let result = category
        .update()
        .key(input.key)
        .title(input.title)
        .detail(input.detail.unwrap_or_default())
        .await;

    match result {
        Ok(()) => {
            invalidate_caches().await;
            let reloaded = find_category(&id).await.unwrap_or(category);
            ApiResponse::success(serde_json::json!(PaymentCategoryResponse::from(reloaded)), "Success", 200)
                .into_response()
        }
        Err(error) => failed(&error.to_string()),
    }
}

/// `DELETE /api/admin/payment-categories/{id}`
pub async fn delete_category(Params(id): Params<String>) -> Response {
    let Some(category) = find_category(&id).await else {
        return not_found("Payment Category Not Found");
    };

    match category.delete().await {
        Ok(()) => {
            invalidate_caches().await;
            ApiResponse::success(serde_json::json!(null), "Success Delete Payment Category", 200)
                .into_response()
        }
        Err(error) => failed(&error.to_string()),
    }
}

/// `GET /api/admin/payment-methods`
/// `POST /api/admin/payment-methods/create`
/// `PUT /api/admin/payment-methods/{id}`
/// `PATCH|POST /api/admin/payment-methods/{id}/toggle`
/// `DELETE /api/admin/payment-methods/{id}`
/// Check the foreign keys the request names, as the `exists` rules do.
/// Load a method's relations and build its API payload.
/// Bump both discovery cache versions after a write.
pub async fn show_category(Params(id): Params<String>) -> Response {
    match find_category(&id).await {
        Some(category) => ApiResponse::success(
            serde_json::json!(PaymentCategoryResponse::from(category)),
            "Success",
            200,
        )
        .into_response(),
        None => not_found("Payment Category Not Found"),
    }
}

