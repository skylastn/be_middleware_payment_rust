//! Order endpoints (`OrderController`).
//!
//! `/api/order/*` is merchant server-to-server traffic, authenticated by the
//! project `Token` header, so the project is already on the request.

use crate::models::response::order::OrderResponse;
use laravel::http::{Json, Request, Response};
use laravel::prelude::*;

use crate::enums::ProjectSlug;
use crate::models::{Order, Project};
use crate::services::payment::gateway;
use crate::models::request::payment::OrderFilters;
use crate::services::payment::order_query_service::{self, OrderQueryService};
use crate::support::{ApiResponse, FormatHelper, LogHelper, PaginationHelper, pagination_helper};


impl From<Order> for OrderResponse {
    fn from(order: Order) -> Self {
        Self {
            id: order.id,
            payment_repository_id: order.payment_repository_id,
            gateway_reference: order.gateway_reference,
            gateway_bill_number: order.gateway_bill_number,
            mode: order.mode.as_str().to_owned(),
            r#type: order.r#type,
            reference: order.reference,
            name: order.name,
            payment_method: order.payment_method,
            amount: order.amount.to_f64().unwrap_or(0.0),
            value: order.value,
            status: order.status.map(|status| status.as_str().to_owned()),
            url: order.url,
            return_url: order.return_url,
            notes: order.notes,
            address: order.address,
            phone: order.phone,
            email: order.email,
            request: order.request,
            response: order.response,
            callback: order.callback,
            expired_at: order.expired_at.map(FormatHelper::format_timestamp),
            created_at: order.created_at.map(FormatHelper::format_timestamp),
            updated_at: order.updated_at.map(FormatHelper::format_timestamp),
        }
    }
}

/// `GET /api/order`
pub async fn index(request: Request) -> Response {
    let project = Project::from_request(&request);

    match OrderQueryService::paginated_orders(&filters_from(&request, project, None)).await {
        Ok((total, rows)) => {
            let per_page = PaginationHelper::per_page(
                query(&request, "per_page").or_else(|| query(&request, "perPage")).as_deref(),
                pagination_helper::DEFAULT_PER_PAGE,
                pagination_helper::MAX_PER_PAGE,
            );
            let page = query(&request, "page").and_then(|page| page.parse().ok()).unwrap_or(1);
            let payload: Vec<OrderResponse> = rows.into_iter().map(Into::into).collect();

            ApiResponse::pagination(total, per_page, page, serde_json::json!(payload)).into_response()
        }
        Err(error) => {
            tracing::error!(%error, "Failed to list orders");
            failed(&error.to_string())
        }
    }
}

/// `GET /api/order/summary`
pub async fn summary(request: Request) -> Response {
    let project = Project::from_request(&request);

    match OrderQueryService::summarize(&filters_from(&request, project, None)).await {
        Ok(summary) => {
            let breakdown: serde_json::Map<String, serde_json::Value> = summary
                .status_breakdown
                .iter()
                .map(|(status, entry)| {
                    (
                        status.clone(),
                        serde_json::json!({
                            "count": entry.count,
                            "amount": entry.amount.to_f64().unwrap_or(0.0),
                        }),
                    )
                })
                .collect();

            ApiResponse::success(
                serde_json::json!({
                    "total_orders": summary.total_orders,
                    "total_amount": summary.total_amount.to_f64().unwrap_or(0.0),
                    "average_amount": summary.average_amount.to_f64().unwrap_or(0.0),
                    "status_breakdown": breakdown,
                }),
                "Success",
                200,
            )
            .into_response()
        }
        Err(error) => {
            tracing::error!(%error, "Failed to summarize orders");
            failed(&error.to_string())
        }
    }
}

/// `GET /api/order/detail`
pub async fn detail(request: Request) -> Response {
    let project = Project::from_request(&request);
    let reference = query(&request, "reference").unwrap_or_default();

    let Some(project) = project else {
        return ApiResponse::unauthorized(serde_json::json!("Unauthorized"), "Unauthorized", 401)
            .into_response();
    };

    match Order::query()
        .filter(Order::reference.eq(reference))
        .filter(Order::r#type.eq(project.r#type.clone()))
        .order_by(Order::created_at.desc())
        .first()
        .await
    {
        Ok(Some(order)) => ApiResponse::success(
            serde_json::json!(OrderResponse::from(order)),
            "Success",
            200,
        )
        .into_response(),
        Ok(None) => failed("Unknown Order"),
        Err(error) => {
            tracing::error!(%error, "Failed to fetch order detail");
            failed(&error.to_string())
        }
    }
}

/// `POST /api/order/create`
///
/// Takes the per-reference Redis lock, creates the order through the
/// gateway's adapter, and releases the lock whatever happens.
pub async fn store(request: Request) -> Response {
    let Some(project) = Project::from_request(&request).cloned() else {
        return ApiResponse::unauthorized(serde_json::json!("Unauthorized"), "Unauthorized", 401)
            .into_response();
    };
    let ip = request.ip().to_string();
    let payload: serde_json::Value = request.json().unwrap_or(serde_json::Value::Null);
    LogHelper::send_log(
        "Request Create Order",
        &payload,
        Some(project.id),
        "request_create_order",
        &ip,
    )
    .await;

    let reference = ["reference", "merchantOrderId", "order_id"]
        .iter()
        .find_map(|name| payload.get(name).and_then(|value| match value {
            serde_json::Value::String(text) => Some(text.clone()),
            serde_json::Value::Number(number) => Some(number.to_string()),
            _ => None,
        }));

    let lock_key = reference.as_ref().map(|reference| format!("lock:order:create:{}:{reference}", project.r#type));

    if let Some(lock_key) = &lock_key
        && !crate::services::RedisService::lock(lock_key, 30).await
    {
        return ApiResponse::failed_simple(
            serde_json::json!("Duplicate order request detected. Please wait a few seconds before retrying."),
            "Duplicate Order Request",
            409,
        )
        .into_response();
    }

    let slug = project.slug_enum();
    let result = gateway::create_order(slug, &project, &payload).await;

    if let Some(lock_key) = &lock_key {
        let _ = crate::services::RedisService::unlock(lock_key).await;
    }

    match result {
        Ok((_order, creation)) => {
            ApiResponse::success(creation.to_api_payload(slug), "Success", 200).into_response()
        }
        Err(error) => {
            LogHelper::send_error_log(
                &error.message,
                &serde_json::json!({ "reference": reference, "code": error.code }),
                Some(project.id),
                "error_create_order",
                &ip,
            )
            .await;
            failed_with_code(&error.message, error.code)
        }
    }
}

/// `POST /api/order/stripe/confirm`
///
/// Confirms the PaymentIntent of an order created with the direct card flow.
pub async fn confirm_stripe(request: Request) -> Response {
    let Some(project) = Project::from_request(&request).cloned() else {
        return ApiResponse::unauthorized(serde_json::json!("Unauthorized"), "Unauthorized", 401)
            .into_response();
    };
    let ip = request.ip().to_string();

    if project.slug_enum() != ProjectSlug::Stripe {
        return failed("Stripe confirm only supported for Stripe projects");
    }

    let payload: serde_json::Value = request.json().unwrap_or(serde_json::Value::Null);
    let reference = payload
        .get("reference")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned);
    let order_request = crate::models::request::payment::OrderRequest::from_payload(&payload);

    // The status change, response, and history row commit together, as the
    // PHP controller's DB transaction. The adapter's GatewayError is parked
    // here so the merchant still gets its message and HTTP code.
    let connection = match laravel::db::default_connection() {
        Ok(connection) => connection,
        Err(error) => {
            let message = error.to_string();
            LogHelper::send_error_log(
                &message,
                &serde_json::json!({ "reference": reference, "code": 400 }),
                Some(project.id),
                "error_confirm_stripe",
                &ip,
            )
            .await;
            return failed_with_code(&message, 400);
        }
    };
    let mut failure: Option<crate::exceptions::GatewayError> = None;
    let written = connection
        .transaction(async |_connection| {
            crate::services::payment::gateway::stripe::confirm_card_payment(&project, &order_request, &payload)
                .await
                .map_err(|error| {
                    let message = error.message.clone();
                    failure = Some(error);
                    laravel::Error::msg(message)
                })
        })
        .await;

    match written {
        Ok(result) => ApiResponse::success(result, "Success", 200).into_response(),
        Err(error) => {
            let error = failure.unwrap_or_else(|| crate::exceptions::GatewayError::new(error.to_string()));
            LogHelper::send_error_log(
                &error.message,
                &serde_json::json!({ "reference": reference, "code": error.code }),
                Some(project.id),
                "error_confirm_stripe",
                &ip,
            )
            .await;
            failed_with_code(&error.message, error.code)
        }
    }
}

/// `GET /api/order/checkOrderStatus`
///
/// Inquires the gateway for the order's live status, then normalizes it with
/// the gateway's own vocabulary. The raw payload is included so the client
/// can show gateway-specific details.
pub async fn check_order_status(request: Request) -> Response {
    let Some(project) = Project::from_request(&request).cloned() else {
        return ApiResponse::unauthorized(serde_json::json!("Unauthorized"), "Unauthorized", 401)
            .into_response();
    };
    let ip = request.ip().to_string();

    let reference = query(&request, "reference").unwrap_or_default();

    let order = Order::query()
        .filter(Order::reference.eq(reference.clone()))
        .filter(Order::r#type.eq(project.r#type.clone()))
        .order_by(Order::created_at.desc())
        .first()
        .await;

    let order = match order {
        Ok(Some(order)) => order,
        Ok(None) => return failed("Order Not Found"),
        Err(error) => {
            let message = error.to_string();
            LogHelper::send_error_log(
                &message,
                &serde_json::json!({ "reference": reference }),
                Some(project.id),
                "error_check_order_status",
                &ip,
            )
            .await;
            return failed(&message);
        }
    };

    let slug = project.slug_enum();
    match crate::services::payment::gateway::status::check_status(slug, &order).await {
        Ok(raw) => {
            let normalized = crate::support::order_status_resource::normalize(&order, slug, &raw);

            ApiResponse::success(normalized.to_json(&order, slug, &raw), "Success", 200).into_response()
        }
        Err(error) => {
            LogHelper::send_error_log(
                &error.message,
                &serde_json::json!({ "reference": reference, "code": error.code }),
                Some(project.id),
                "error_check_order_status",
                &ip,
            )
            .await;
            failed_with_code(&error.message, error.code)
        }
    }
}

/// `POST /api/order/set-success`
///
/// Marks an order SUCCESS on the merchant's request and sends its callback.
/// An order that is already successful is returned untouched.
pub async fn set_success(request: Request) -> Response {
    let Some(project) = Project::from_request(&request).cloned() else {
        return ApiResponse::unauthorized(serde_json::json!("Unauthorized"), "Unauthorized", 401)
            .into_response();
    };
    let ip = request.ip().to_string();

    let payload: serde_json::Value = request.json().unwrap_or(serde_json::Value::Null);
    let reference = payload
        .get("reference")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_owned();

    let order = Order::query()
        .filter(Order::reference.eq(reference.clone()))
        .filter(Order::r#type.eq(project.r#type.clone()))
        .order_by(Order::created_at.desc())
        .first()
        .await;

    let order = match order {
        Ok(Some(order)) => order,
        Ok(None) => return failed("Order Not Found"),
        Err(error) => {
            let message = error.to_string();
            LogHelper::send_error_log(
                &message,
                &serde_json::json!({ "reference": reference }),
                Some(project.id),
                "error_set_success",
                &ip,
            )
            .await;
            return failed(&message);
        }
    };

    if order.status.is_some_and(|status| status.is_success()) {
        return ApiResponse::success(serde_json::json!(OrderResponse::from(order)), "Success", 200)
            .into_response();
    }

    let previous_status = order.status;
    let mut order = order;
    // The status change and its history row commit together, as the PHP
    // controller's DB transaction.
    let connection = match laravel::db::default_connection() {
        Ok(connection) => connection,
        Err(error) => {
            let message = error.to_string();
            LogHelper::send_error_log(
                &message,
                &serde_json::json!({ "reference": reference }),
                Some(project.id),
                "error_set_success",
                &ip,
            )
            .await;
            return failed(&message);
        }
    };
    let written = connection
        .transaction(async |_connection| {
            order.update().status(crate::enums::OrderStatus::Success).await?;

            crate::services::payment::order_service::OrderService::log_history(
                &order,
                crate::enums::OrderStatus::Success,
                "SET_SUCCESS_MERCHANT",
                Some("Order status manually marked as SUCCESS by merchant request"),
                Some(&payload),
                previous_status,
            )
            .await?;

            Ok(())
        })
        .await;
    if let Err(error) = written {
        let message = error.to_string();
        LogHelper::send_error_log(
            &message,
            &serde_json::json!({ "reference": reference }),
            Some(project.id),
            "error_set_success",
            &ip,
        )
        .await;
        return failed(&message);
    }

    let params = serde_json::json!({
        "merchantOrderId": order.merchant_order_id(),
        "reference": order.reference,
        "paymentCode": order.payment_method,
        "amount": order.amount.to_f64().unwrap_or(0.0) as i64,
        "status": crate::enums::OrderStatus::Success.as_str(),
        "resultCode": "00",
    });
    // The PHP job retries a failed delivery; a direct send would drop it.
    let _ = crate::jobs::SendMerchantCallback {
        token: project.value.clone(),
        params,
        url_callback: project.callback.clone(),
    }
    .dispatch()
    .await;

    let reloaded = Order::find(order.id.clone()).await.ok().flatten().unwrap_or(order);
    ApiResponse::success(serde_json::json!(OrderResponse::from(reloaded)), "Success", 200).into_response()
}

/// Read the filters of the order list from the request.
fn filters_from(request: &Request, project: Option<&Project>, allowed: Option<Vec<String>>) -> OrderFilters {
    let email = query(request, "email").or_else(|| query(request, "order_email"));

    OrderFilters {
        per_page: PaginationHelper::per_page(
            query(request, "per_page").or_else(|| query(request, "perPage")).as_deref(),
            pagination_helper::DEFAULT_PER_PAGE,
            pagination_helper::MAX_PER_PAGE,
        ),
        page: query(request, "page").and_then(|page| page.parse().ok()).unwrap_or(1).max(1),
        search: query(request, "search"),
        mode: query(request, "mode"),
        status: query(request, "status"),
        // A merchant only sees its own project type.
        r#type: match project {
            Some(project) => Some(project.r#type.clone()),
            None => query(request, "type"),
        },
        start_date: query(request, "start_date").or_else(|| query(request, "startDate")),
        end_date: query(request, "end_date").or_else(|| query(request, "endDate")),
        payment_repository_id: query(request, "payment_repository_id")
            .or_else(|| query(request, "paymentRepositoryId")),
        email: email.map(|email| order_query_service::parse_email_list(&email).join(",")),
        hour: query(request, "hour").or_else(|| query(request, "jam")),
        start_time: query(request, "start_time")
            .or_else(|| query(request, "startTime"))
            .or_else(|| query(request, "start_hour"))
            .or_else(|| query(request, "startHour")),
        end_time: query(request, "end_time")
            .or_else(|| query(request, "endTime"))
            .or_else(|| query(request, "end_hour"))
            .or_else(|| query(request, "endHour")),
        allowed_repository_ids: allowed,
    }
}

/// The standard failure envelope, HTTP 400.
fn failed(message: &str) -> Response {
    ApiResponse::failed_simple(serde_json::json!(message), message, 400).into_response()
}

/// A failure whose envelope carries `code`, still HTTP 400 as the PHP helper.
fn failed_with_code(message: &str, code: u16) -> Response {
    ApiResponse::failed_simple(serde_json::json!(message), message, code).into_response()
}

/// Read one query-string parameter.
fn query(request: &Request, name: &str) -> Option<String> {
    let query = request.uri().query()?;

    query.split('&').find_map(|pair| {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        (percent_decode(key) == name).then(|| percent_decode(value))
    })
}

fn percent_decode(value: &str) -> String {
    let replaced = value.replace('+', " ");
    let bytes = replaced.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;

    while index < bytes.len() {
        if bytes[index] == b'%'
            && index + 2 < bytes.len()
            && let Ok(text) = std::str::from_utf8(&bytes[index + 1..index + 3])
            && let Ok(byte) = u8::from_str_radix(text, 16)
        {
            decoded.push(byte);
            index += 3;
            continue;
        }

        decoded.push(bytes[index]);
        index += 1;
    }

    String::from_utf8_lossy(&decoded).into_owned()
}

/// The project of a request, set by the project-token middleware.
trait ProjectFromRequest {
    fn from_request(request: &Request) -> Option<&Project>;
}

impl ProjectFromRequest for Project {
    fn from_request(request: &Request) -> Option<&Project> {
        request.extension::<Project>()
    }
}

/// Unused marker keeping the `ProjectSlug` and `Json` imports meaningful.
#[allow(dead_code)]
fn _markers() -> (ProjectSlug, fn(serde_json::Value) -> Json<serde_json::Value>) {
    (ProjectSlug::Duitku, Json)
}

/// `GET /api/admin/orders/{id}`
///
/// A user with a limited repository scope cannot read an order outside it.
pub async fn admin_show(Params(id): Params<String>, request: Request) -> Response {
    let Some(order) = Order::find(id).await.ok().flatten() else {
        return failed_with_code("Order Not Found", 404);
    };

    if let Some(repository_id) = order.payment_repository_id.as_deref()
        && !repository_accessible(&request, repository_id).await
    {
        return failed_with_code("Order Not Found", 404);
    }

    ApiResponse::success(serde_json::json!(OrderResponse::from(order)), "Success", 200).into_response()
}

/// `POST /api/admin/orders/{id}/set-success`
///
/// Marks the order SUCCESS, logs the change, and dispatches the merchant
/// callback and the socket notification.
pub async fn admin_set_success(Params(id): Params<String>, request: Request) -> Response {
    let Some(order) = Order::find(id.clone()).await.ok().flatten() else {
        return failed_with_code("Order Not Found", 404);
    };
    if let Some(repository_id) = order.payment_repository_id.as_deref()
        && !repository_accessible(&request, repository_id).await
    {
        return failed_with_code("Order Not Found", 404);
    }

    if order.status.is_some_and(|status| status.is_success()) {
        return ApiResponse::success(
            serde_json::json!(OrderResponse::from(order)),
            "Order status updated to SUCCESS and callback sent.",
            200,
        )
        .into_response();
    }

    // The project carries the callback target.
    let Some(project) = Project::query()
        .filter(Project::r#type.eq(order.r#type.clone()))
        .order_by(Project::id.desc())
        .first()
        .await
        .ok()
        .flatten()
    else {
        return failed_with_code("Project Not Found", 404);
    };

    let updated_by = request
        .user::<crate::models::User>()
        .await
        .ok()
        .flatten()
        .map(|user| user.email)
        .unwrap_or_else(|| String::from("admin"));

    let previous_status = order.status;
    let mut order = order;
    // The status change and its history row commit together, as the PHP
    // controller's DB transaction.
    let connection = match laravel::db::default_connection() {
        Ok(connection) => connection,
        Err(error) => {
            tracing::error!(%error, order_id = %id, "Failed to get DB connection for admin_set_success");
            return failed(&error.to_string());
        }
    };
    let written = connection
        .transaction(async |_connection| {
            order.update().status(crate::enums::OrderStatus::Success).await?;

            crate::services::payment::order_service::OrderService::log_history(
                &order,
                crate::enums::OrderStatus::Success,
                "SET_SUCCESS_ADMIN",
                Some("Order status manually marked as SUCCESS by admin"),
                Some(&serde_json::json!({"updated_by": updated_by})),
                previous_status,
            )
            .await?;

            Ok::<(), laravel::Error>(())
        })
        .await;
    if let Err(error) = written {
        tracing::error!(%error, order_id = %id, "Failed to mark order as SUCCESS by admin");
        return failed(&error.to_string());
    }

    let mut params = callback_params(&order);
    params["status"] = serde_json::json!(crate::enums::OrderStatus::Success.as_str());
    params["resultCode"] = serde_json::json!("00");

    if !project.value.is_empty() && !project.callback.is_empty() {
        // The PHP job retries a failed delivery; a direct send would drop it.
    let _ = crate::jobs::SendMerchantCallback {
        token: project.value.clone(),
        params,
        url_callback: project.callback.clone(),
    }
    .dispatch()
    .await;
    }
    if !order.reference.is_empty() {
        let _ = crate::jobs::SendNotificationJob {
            reference: order.reference.clone(),
        }
        .dispatch()
        .await;
    }

    let reloaded = Order::find(order.id.clone()).await.ok().flatten().unwrap_or(order);
    ApiResponse::success(
        serde_json::json!(OrderResponse::from(reloaded)),
        "Order status updated to SUCCESS and callback sent.",
        200,
    )
    .into_response()
}

/// `POST /api/admin/orders/{id}/resend-callback`
pub async fn admin_resend_callback(Params(id): Params<String>, request: Request) -> Response {
    let Some(order) = Order::find(id).await.ok().flatten() else {
        return failed_with_code("Order Not Found", 404);
    };
    if let Some(repository_id) = order.payment_repository_id.as_deref()
        && !repository_accessible(&request, repository_id).await
    {
        return failed_with_code("Order Not Found", 404);
    }

    if !order.status.is_some_and(|status| status.is_success()) {
        return failed("Only successful orders can resend callback.");
    }

    let project = Project::query()
        .filter(Project::r#type.eq(order.r#type.clone()))
        .order_by(Project::id.desc())
        .first()
        .await
        .ok()
        .flatten();
    let Some(project) = project.filter(|project| !project.value.is_empty() && !project.callback.is_empty()) else {
        return failed("Project callback configuration is incomplete.");
    };

    let updated_by = request
        .user::<crate::models::User>()
        .await
        .ok()
        .flatten()
        .map(|user| user.email)
        .unwrap_or_else(|| String::from("admin"));

    if let Err(error) = crate::services::payment::order_service::OrderService::log_history(
        &order,
        crate::enums::OrderStatus::Success,
        "RESEND_CALLBACK_ADMIN",
        Some("Merchant callback resent by admin"),
        Some(&serde_json::json!({"updated_by": updated_by})),
        order.status,
    )
    .await
    {
        tracing::error!(%error, order_id = %order.id, "Failed to log history when resending callback");
        return failed(&error.to_string());
    }

    let params = callback_params(&order);
    // The PHP job retries a failed delivery; a direct send would drop it.
    let _ = crate::jobs::SendMerchantCallback {
        token: project.value.clone(),
        params,
        url_callback: project.callback.clone(),
    }
    .dispatch()
    .await;

    let message = format!("Callback resent for {}.", order.reference);
    ApiResponse::success(serde_json::json!(null), &message, 200).into_response()
}

/// The merchant callback params of an order (`extractCallbackParams`).
fn callback_params(order: &Order) -> serde_json::Value {
    serde_json::json!({
        "merchantOrderId": if order.merchant_order_id().is_empty() { order.reference.clone() } else { order.merchant_order_id() },
        "reference": order.reference,
        "paymentCode": order.payment_method,
        "amount": order.amount.to_f64().unwrap_or(0.0) as i64,
    })
}

/// Whether the signed-in user may see the given repository.
async fn repository_accessible(request: &Request, repository_id: &str) -> bool {
    match request.user::<crate::models::User>().await {
        Ok(user) => crate::services::AccessService::can_access_repository(user.as_ref(), repository_id)
            .await
            .unwrap_or(false),
        Err(_) => false,
    }
}

/// `GET /api/admin/orders`
///
/// The same listing as the merchant endpoint, but scoped by the signed-in
/// user's access instead of a project token.
pub async fn admin_index(request: Request) -> Response {
    let allowed = match request.user::<crate::models::User>().await {
        Ok(user) => crate::services::AccessService::allowed_order_repository_ids(user.as_ref()).await,
        Err(error) => {
            tracing::error!(%error, "Failed to load user for admin order list");
            return failed(&error.to_string());
        }
    };
    let allowed = match allowed {
        Ok(allowed) => allowed,
        Err(error) => {
            tracing::error!(%error, "Failed to resolve allowed repositories for admin order list");
            return failed(&error.to_string());
        }
    };

    match OrderQueryService::paginated_orders(&filters_from(&request, None, allowed)).await {
        Ok((total, rows)) => {
            let per_page = PaginationHelper::per_page(
                query(&request, "per_page").or_else(|| query(&request, "perPage")).as_deref(),
                pagination_helper::DEFAULT_PER_PAGE,
                pagination_helper::MAX_PER_PAGE,
            );
            let page = query(&request, "page").and_then(|page| page.parse().ok()).unwrap_or(1);
            let payload: Vec<OrderResponse> = rows.into_iter().map(Into::into).collect();

            ApiResponse::pagination(total, per_page, page, serde_json::json!(payload)).into_response()
        }
        Err(error) => {
            tracing::error!(%error, "Failed to list admin orders");
            failed(&error.to_string())
        }
    }
}

/// `GET /api/admin/orders/summary`
pub async fn admin_summary(request: Request) -> Response {
    let allowed = match request.user::<crate::models::User>().await {
        Ok(user) => crate::services::AccessService::allowed_order_repository_ids(user.as_ref()).await,
        Err(error) => {
            tracing::error!(%error, "Failed to load user for admin order summary");
            return failed(&error.to_string());
        }
    };
    let allowed = match allowed {
        Ok(allowed) => allowed,
        Err(error) => {
            tracing::error!(%error, "Failed to resolve allowed repositories for admin order summary");
            return failed(&error.to_string());
        }
    };

    match OrderQueryService::summarize(&filters_from(&request, None, allowed)).await {
        Ok(summary) => {
            let breakdown: serde_json::Map<String, serde_json::Value> = summary
                .status_breakdown
                .iter()
                .map(|(status, entry)| {
                    (
                        status.clone(),
                        serde_json::json!({
                            "count": entry.count,
                            "amount": entry.amount.to_f64().unwrap_or(0.0),
                        }),
                    )
                })
                .collect();

            ApiResponse::success(
                serde_json::json!({
                    "total_orders": summary.total_orders,
                    "total_amount": summary.total_amount.to_f64().unwrap_or(0.0),
                    "average_amount": summary.average_amount.to_f64().unwrap_or(0.0),
                    "status_breakdown": breakdown,
                }),
                "Success",
                200,
            )
            .into_response()
        }
        Err(error) => {
            tracing::error!(%error, "Failed to summarize admin orders");
            failed(&error.to_string())
        }
    }
}
