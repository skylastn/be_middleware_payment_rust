//! Client checkout endpoints (`ClientPaymentController`).
//!
//! These routes are used by the customer's checkout page, authenticated by a
//! single-use token from Redis rather than by the merchant's project token.

use crate::models::response::order::OrderResponse;
use laravel::http::{Request, Response};
use laravel::prelude::*;

use crate::enums::ProjectSlug;
use crate::models::{Order, Project};
use crate::services::payment::gateway;
use crate::services::payment::payment_discovery_service::PaymentDiscoveryService;
use crate::support::{ApiResponse, LogHelper};

/// `GET /api/client/order/detail`
pub async fn order_detail(request: Request) -> Response {
    let Some(project) = request.extension::<Project>().cloned() else {
        return unauthorized();
    };
    let ip = request.ip().to_string();
    let reference = query(&request, "reference").unwrap_or_default();

    let order = Order::query()
        .filter(Order::reference.eq(reference.clone()))
        .filter(Order::r#type.eq(project.r#type.clone()))
        .order_by(Order::created_at.desc())
        .first()
        .await;

    match order {
        Ok(Some(order)) => ApiResponse::success(
            serde_json::json!(OrderResponse::from(order)),
            "Success",
            200,
        )
        .into_response(),
        Ok(None) => ApiResponse::failed_simple(serde_json::json!("Unknown Order"), "Unknown Order", 400)
            .into_response(),
        Err(error) => {
            let message = error.to_string();
            LogHelper::send_error_log(
                &message,
                &serde_json::json!({ "reference": reference }),
                Some(project.id),
                "error_client_order_detail",
                &ip,
            )
            .await;
            ApiResponse::failed_simple(serde_json::json!(message), &message, 400).into_response()
        }
    }
}

/// `GET /api/client/order/checkOrderStatus`
pub async fn check_order_status(request: Request) -> Response {
    let Some(project) = request.extension::<Project>().cloned() else {
        return unauthorized();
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
        Ok(None) => {
            return ApiResponse::failed_simple(serde_json::json!("Order Not Found"), "Order Not Found", 400)
                .into_response();
        }
        Err(error) => {
            let message = error.to_string();
            LogHelper::send_error_log(
                &message,
                &serde_json::json!({ "reference": reference }),
                Some(project.id),
                "error_client_check_order_status",
                &ip,
            )
            .await;
            return ApiResponse::failed_simple(serde_json::json!(message), &message, 400)
                .into_response();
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
                "error_client_check_order_status",
                &ip,
            )
            .await;
            ApiResponse::failed_simple(serde_json::json!(error.message), &error.message, 400).into_response()
        }
    }
}

/// `POST /api/client/order/createPayment`
///
/// Takes the per-reference Redis lock, reruns the gateway's order creation for
/// the stored order's project, and releases the lock whatever happens.
pub async fn create_payment(request: Request) -> Response {
    let Some(project) = request.extension::<Project>().cloned() else {
        return unauthorized();
    };
    let ip = request.ip().to_string();

    let payload: serde_json::Value = request.json().unwrap_or(serde_json::Value::Null);
    let reference = payload
        .get("reference")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned);

    let lock_key = reference.as_ref().map(|reference| format!("lock:client:payment:{reference}"));
    if let Some(lock_key) = &lock_key
        && !crate::services::RedisService::lock(lock_key, 30).await
    {
        return ApiResponse::failed_simple(
            serde_json::json!("Payment request is already being processed. Please wait."),
            "Duplicate Payment Request",
            409,
        )
        .into_response();
    }

    let result = create_payment_inner(&project, &payload, &ip).await;

    if let Some(lock_key) = &lock_key {
        let _ = crate::services::RedisService::unlock(lock_key).await;
    }

    match result {
        Ok(response) => response,
        Err(message) => ApiResponse::failed_simple(serde_json::json!(message), &message, 400).into_response(),
    }
}

async fn create_payment_inner(
    project: &Project,
    payload: &serde_json::Value,
    ip: &str,
) -> Result<Response, String> {
    let reference = payload
        .get("reference")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();

    let Some(order) = Order::query()
        .filter(Order::reference.eq(reference))
        .filter(Order::r#type.eq(project.r#type.clone()))
        .order_by(Order::created_at.desc())
        .first()
        .await
        .map_err(|error| error.to_string())?
    else {
        return Err(String::from("Order Not Found"));
    };

    match project.slug_enum() {
        slug @ (ProjectSlug::Duitku
        | ProjectSlug::Spnpay
        | ProjectSlug::Stripe
        | ProjectSlug::Paprika
        | ProjectSlug::BankAgi) => {
            match gateway::create_order_payment(slug, project, payload, &order).await {
                Ok((_order, creation)) => Ok(ApiResponse::success(
                    creation.to_api_payload(slug),
                    "Success",
                    200,
                )
                .into_response()),
                Err(error) => {
                    LogHelper::send_error_log(
                        &error.message,
                        &serde_json::json!({ "reference": reference, "code": error.code }),
                        Some(project.id),
                        "error_client_create_payment",
                        ip,
                    )
                    .await;
                    Err(error.message)
                }
            }
        }
        other => {
            let message = format!(
                "Unsupported payment gateway for client checkout: {}",
                other.as_str()
            );
            LogHelper::send_error_log(
                &message,
                &serde_json::json!({ "reference": reference }),
                Some(project.id),
                "error_client_create_payment",
                ip,
            )
            .await;
            Err(message)
        }
    }
}

/// `GET /api/client/payment/getPaymentCategory`
pub async fn get_payment_category() -> Response {
    match PaymentDiscoveryService::list_categories().await {
        Ok(categories) => {
            let payload: Vec<crate::models::response::payment::PaymentCategoryResponse> =
                categories.into_iter().map(Into::into).collect();

            ApiResponse::success(serde_json::json!(payload), "Success", 200).into_response()
        }
        Err(error) => {
            tracing::error!(%error, "Failed to list payment categories");
            ApiResponse::failed_simple(serde_json::json!(error.to_string()), &error.to_string(), 400)
                .into_response()
        }
    }
}

/// `GET /api/client/payment/getPaymentMethod`
pub async fn get_payment_method(request: Request) -> Response {
    // The client page only offers active methods.
    let filters = crate::models::response::discovery::MethodFilters {
        categories_key: query(&request, "categoriesKey")
            .or_else(|| query(&request, "categoriesKey[]"))
            .map(|value| {
                value
                    .split(',')
                    .map(|item| item.trim().to_owned())
                    .filter(|item| !item.is_empty())
                    .collect()
            })
            .unwrap_or_default(),
        payment_gateway_id: query(&request, "payment_gateway_id")
            .or_else(|| query(&request, "paymentGatewayId")),
        payment_gateway_key: query(&request, "payment_gateway_key")
            .or_else(|| query(&request, "paymentGatewayKey"))
            .or_else(|| query(&request, "from")),
        is_active: Some(true),
        search: query(&request, "search"),
    };

    match PaymentDiscoveryService::list_methods(&filters).await {
        Ok(methods) => {
            let payload: Vec<crate::models::response::payment::PaymentMethodResponse> =
                methods.into_iter().map(Into::into).collect();

            ApiResponse::success(serde_json::json!(payload), "Success", 200).into_response()
        }
        Err(error) => {
            tracing::error!(%error, "Failed to list payment methods");
            ApiResponse::failed_simple(serde_json::json!(error.to_string()), &error.to_string(), 400)
                .into_response()
        }
    }
}

/// `GET /api/client/payment/getDetailPaymentMethod`
pub async fn get_detail_payment_method(request: Request) -> Response {
    let key = query(&request, "key").or_else(|| query(&request, "value"));
    let gateway_id = query(&request, "payment_gateway_id").or_else(|| query(&request, "paymentGatewayId"));
    let gateway_key = query(&request, "payment_gateway_key")
        .or_else(|| query(&request, "paymentGatewayKey"))
        .or_else(|| query(&request, "from"));

    // The client page always sees only active methods.
    match PaymentDiscoveryService::detail_method(key.as_deref(), gateway_id.as_deref(), Some(true), gateway_key.as_deref())
        .await
    {
        Ok(detail) => {
            let payload = match detail {
                Some(view) => Some(
                    crate::models::response::payment::PaymentMethodResponse::from_view_signed(view).await,
                ),
                None => None,
            };
            ApiResponse::success(serde_json::json!(payload), "Success", 200).into_response()
        }
        Err(error) => {
            tracing::error!(%error, "Failed to get payment method detail");
            ApiResponse::failed_simple(serde_json::json!(error.to_string()), &error.to_string(), 400)
                .into_response()
        }
    }
}

fn unauthorized() -> Response {
    ApiResponse::unauthorized(serde_json::json!("Unauthorized"), "Unauthorized", 401).into_response()
}

/// Read one query-string parameter.
fn query(request: &Request, name: &str) -> Option<String> {
    let query = request.uri().query()?;

    url::form_urlencoded::parse(query.as_bytes())
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.into_owned())
}
