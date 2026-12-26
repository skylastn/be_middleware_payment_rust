//! Merchant checkout for an existing order (`PaymentController::createPayment`).

use laravel::http::{Request, Response};
use laravel::prelude::*;

use crate::http::controllers::admin::helpers::{
    failed, not_found, 
};

use crate::support::{ApiResponse, LogHelper};

pub async fn create_payment(request: Request) -> Response {
    let Some(project) = crate::services::ProjectService::from_request(&request).cloned() else {
        return ApiResponse::unauthorized(serde_json::json!("Unauthorized"), "Unauthorized", 401)
            .into_response();
    };
    let ip = request.ip().to_string();

    let payload: serde_json::Value = request.json().unwrap_or(serde_json::Value::Null);
    let reference = payload
        .get("reference")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();

    let order = match crate::models::Order::query()
        .filter(crate::models::Order::reference.eq(reference))
        .filter(crate::models::Order::r#type.eq(project.r#type.clone()))
        .order_by(crate::models::Order::created_at.desc())
        .first()
        .await
    {
        Ok(Some(order)) => order,
        Ok(None) => return not_found("Order Not Found"),
        Err(error) => {
            let message = error.to_string();
            LogHelper::send_error_log(
                &message,
                &serde_json::json!({ "reference": reference }),
                Some(project.id),
                "error_create_payment",
                &ip,
            )
            .await;
            return ApiResponse::failed_simple(serde_json::json!(message), &message, 400).into_response();
        }
    };

    match project.slug_enum() {
        slug @ (crate::enums::ProjectSlug::Duitku
        | crate::enums::ProjectSlug::Spnpay
        | crate::enums::ProjectSlug::Stripe
        | crate::enums::ProjectSlug::Paprika
        | crate::enums::ProjectSlug::BankAgi) => {
            match crate::services::payment::gateway::create_order_payment(
                slug,
                &project,
                &payload,
                &order,
            )
            .await
            {
                Ok((_order, result)) => {
                    ApiResponse::success(result.to_api_payload(slug), "Success", 200).into_response()
                }
                Err(error) => {
                    LogHelper::send_error_log(
                        &error.message,
                        &serde_json::json!({ "reference": reference, "code": error.code }),
                        Some(project.id),
                        "error_create_payment",
                        &ip,
                    )
                    .await;
                    ApiResponse::failed_simple(
                        serde_json::json!(error.message),
                        &error.message,
                        400,
                    )
                    .into_response()
                }
            }
        }
        _ => failed("Undefined Project"),
    }
}
