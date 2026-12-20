//! The queue monitor in the backoffice (`AdminQueueController`).

use laravel::http::{Request, Response};
use laravel::prelude::*;

use crate::http::controllers::admin::helpers::query;
use crate::jobs::TestQueueJob;
use crate::services::QueueMonitorService;
use crate::support::{ApiResponse, PaginationHelper, pagination_helper};

pub async fn overview() -> Response {
    match QueueMonitorService::overview().await {
        Ok(overview) => {
            let body = serde_json::json!({
                "driver": overview.driver,
                "default_queue": overview.default_queue,
                "stats": {
                    "pending": overview.pending,
                    "scheduled": overview.scheduled,
                    "reserved": overview.reserved,
                    "failed": overview.failed,
                    "total_in_queue": overview.pending + overview.scheduled + overview.reserved,
                },
                "details": overview.details,
                "timestamp": overview.timestamp,
            });

            ApiResponse::success(body, "Success Get Queue Overview", 200).into_response()
        }
        Err(error) => crate::support::ApiResponse::failed_simple(serde_json::json!(error.to_string()), "Failed to get queue overview", 500).into_response(),
    }
}

pub async fn active_jobs(request: Request) -> Response {
    let (per_page, page) = pagination(&request);
    let kind = query(&request, "type").unwrap_or_else(|| String::from("all"));

    match QueueMonitorService::active_jobs(&kind, per_page, page).await {
        Ok(jobs) => ApiResponse::pagination(
            jobs.len() as u64,
            per_page,
            page,
            serde_json::json!(jobs),
        )
        .into_response(),
        Err(error) => crate::support::ApiResponse::failed_simple(serde_json::json!(error.to_string()), "Failed to get active queue jobs", 500).into_response(),
    }
}

pub async fn failed_jobs(request: Request) -> Response {
    let (per_page, page) = pagination(&request);
    let search = query(&request, "search");

    match QueueMonitorService::failed_jobs(search.as_deref(), per_page, page).await {
        Ok(jobs) => ApiResponse::pagination(
            jobs.len() as u64,
            per_page,
            page,
            serde_json::json!(jobs),
        )
        .into_response(),
        Err(error) => crate::support::ApiResponse::failed_simple(serde_json::json!(error.to_string()), "Failed to get failed queue jobs", 500).into_response(),
    }
}

pub async fn retry_failed_job(Params(id): Params<String>) -> Response {
    match QueueMonitorService::retry_failed_job(&id).await {
        Ok(()) => ApiResponse::success(
            serde_json::json!({"success": true, "message": format!("Job {id} pushed back to the queue")}),
            "Job retry initiated",
            200,
        )
        .into_response(),
        Err(error) => crate::support::ApiResponse::failed_simple(serde_json::json!(error.to_string()), "Failed to retry job", 500).into_response(),
    }
}

pub async fn retry_all_failed_jobs() -> Response {
    match QueueMonitorService::retry_failed_job("all").await {
        Ok(()) => ApiResponse::success(
            serde_json::json!({"success": true, "message": "All failed jobs pushed back to the queue"}),
            "All failed jobs retry initiated",
            200,
        )
        .into_response(),
        Err(error) => crate::support::ApiResponse::failed_simple(serde_json::json!(error.to_string()), "Failed to retry all jobs", 500).into_response(),
    }
}

pub async fn forget_failed_job(Params(id): Params<String>) -> Response {
    match QueueMonitorService::forget_failed_job(&id).await {
        Ok(()) => ApiResponse::success(
            serde_json::json!({"success": true, "message": format!("Job {id} deleted")}),
            "Failed job deleted",
            200,
        )
        .into_response(),
        Err(error) => crate::support::ApiResponse::failed_simple(serde_json::json!(error.to_string()), "Failed to delete failed job", 500).into_response(),
    }
}

pub async fn flush_failed_jobs() -> Response {
    match QueueMonitorService::flush_failed_jobs().await.map(drop) {
        Ok(()) => ApiResponse::success(
            serde_json::json!({"success": true, "message": "All failed jobs flushed"}),
            "All failed jobs flushed",
            200,
        )
        .into_response(),
        Err(error) => crate::support::ApiResponse::failed_simple(serde_json::json!(error.to_string()), "Failed to flush jobs", 500).into_response(),
    }
}

pub async fn test_dispatch(request: Request) -> Response {
    let payload: serde_json::Value = request.json().unwrap_or(serde_json::Value::Null);

    let message = payload
        .get("message")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned)
        .unwrap_or_else(|| format!("Test job dispatched from Backoffice at {}", laravel::now()));

    let delay_seconds = payload
        .get("delay_seconds")
        .and_then(|value| value.as_i64().or_else(|| value.as_str().and_then(|text| text.parse().ok())))
        .unwrap_or(0);

    let mut dispatch = TestQueueJob {
        message: message.clone(),
    }
    .dispatch();

    let note = if delay_seconds > 0 {
        let run_at: laravel::time::Timestamp =
            (laravel::now() + jiff::Span::new().seconds(delay_seconds)).into();
        dispatch = dispatch.delay(run_at);
        format!("Dispatched with {delay_seconds}s delay")
    } else {
        String::from("Dispatched immediately")
    };

    match dispatch.await {
        Ok(_) => ApiResponse::success(
            serde_json::json!({
                "success": true,
                "note": note,
                "message": message,
                "queue": laravel::config().queue.default,
                "dispatched_at": laravel::now().to_string(),
            }),
            "Test job successfully dispatched",
            200,
        )
        .into_response(),
        Err(error) => crate::support::ApiResponse::failed_simple(serde_json::json!(error.to_string()), "Failed to dispatch test job", 500).into_response(),
    }
}

///
/// Answers the dashboard payload directly, without the API envelope, as the
/// PHP controller does with `response()->json(...)`.
/// Read `per_page` and `page` from the query string, clamped as PHP does.
fn pagination(request: &Request) -> (u64, u64) {
    let per_page = PaginationHelper::per_page(
        query(request, "per_page").or_else(|| query(request, "perPage")).as_deref(),
        20,
        pagination_helper::MAX_PER_PAGE,
    );
    let page = query(request, "page")
        .and_then(|page| page.parse().ok())
        .unwrap_or(1)
        .max(1);

    (per_page, page)
}


