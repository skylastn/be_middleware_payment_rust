//! The backoffice dashboard (`AdminDashboardController`).

use laravel::http::{Request, Response};


pub async fn dashboard(request: Request) -> Response {
    use laravel::prelude::IntoResponse as _;

    let filters = crate::models::request::dashboard::DashboardFiltersRequest::from_query(request.uri().query());

    match crate::services::DashboardService::monitoring_data(&filters).await {
        Ok(data) => laravel::http::Json(data).into_response(),
        Err(error) => {
            tracing::error!(%error, "Failed to load the dashboard");
            crate::support::ApiResponse::failed_simple(
                serde_json::json!(error.to_string()),
                "Failed to load the dashboard",
                500,
            )
            .into_response()
        }
    }
}
