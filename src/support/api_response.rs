//! The API response envelope (`App\Http\Helper\ResponseHelper`).
//!
//! The PHP app has an unusual contract that merchant clients depend on:
//!
//! - `successResponse` always answers HTTP **200**, whatever the `code` says.
//! - `failedResponse` always answers HTTP **400**, even when `code` is 404 or 500.
//!
//! The envelope is kept byte-for-byte compatible. Fixing the status codes is a
//! separate decision that needs the merchants' agreement.

use serde_json::{Value, json};

use laravel::http::{Json, StatusCode};

/// A normalized API response, ready to be turned into an HTTP response.
#[derive(Debug, Clone, PartialEq)]
pub struct ApiResponse {
    body: Value,
    status: StatusCode,
}

impl ApiResponse {
    /// Build a response from an already-formed envelope and an HTTP status.
    pub fn new(body: Value, status: StatusCode) -> Self {
        Self { body, status }
    }

    /// Envelope of a successful call. Always HTTP 200.
    pub fn success(data: Value, message: &str, code: u16) -> Self {
        Self::new(
            json!({
                "status": true,
                "code": code,
                "message": message,
                "data": data,
            }),
            StatusCode::OK,
        )
    }

    /// Envelope of a failed call. Always HTTP 400, as the PHP helper.
    pub fn failed(data: Value, message: &str, code: u16, line: u32, file: &str) -> Self {
        Self::new(
            json!({
                "status": false,
                "code": code,
                "message": message,
                "line": line,
                "file": file,
                "data": data,
            }),
            StatusCode::BAD_REQUEST,
        )
    }

    /// Envelope of a failed call without source location.
    pub fn failed_simple(data: Value, message: &str, code: u16) -> Self {
        Self::failed(data, message, code, 0, "")
    }

    /// Unauthorized envelope. This is the only failure that carries its own
    /// HTTP status.
    pub fn unauthorized(data: Value, message: &str, code: u16) -> Self {
        let status = StatusCode::from_u16(code).unwrap_or(StatusCode::UNAUTHORIZED);
        Self::new(
            json!({
                "status": false,
                "code": code,
                "message": message,
                "data": data,
            }),
            status,
        )
    }

    /// Paginated list envelope, as `ResponseHelper::formatPagination`.
    pub fn pagination(total: u64, per_page: u64, current_page: u64, items: Value) -> Self {
        Self::new(
            json!({
                "status": true,
                "code": 200,
                "message": "Success",
                "total": total,
                "perPage": per_page,
                "currentPage": current_page,
                "data": items,
            }),
            StatusCode::OK,
        )
    }

    pub fn status(&self) -> StatusCode {
        self.status
    }

    pub fn body(&self) -> &Value {
        &self.body
    }

    pub fn into_json(self) -> Json<Value> {
        Json(self.body)
    }
}

impl laravel::http::IntoResponse for ApiResponse {
    fn into_response(self) -> laravel::http::Response {
        (self.status, Json(self.body)).into_response()
    }
}
