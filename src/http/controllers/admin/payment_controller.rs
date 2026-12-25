//! Merchant checkout for an existing order (`PaymentController::createPayment`).

use laravel::http::{Request, Response};
use laravel::prelude::*;

use crate::http::controllers::admin::helpers::{
    failed, not_found, 
};

use crate::support::ApiResponse;

pub async fn create_payment(request: Request) -> Response {
    let Some(project) = crate::services::ProjectService::from_request(&request).cloned() else {
        return ApiResponse::unauthorized(serde_json::json!("Unauthorized"), "Unauthorized", 401)
            .into_response();
    };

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
        Err(error) => return failed(&error.to_string()),
    };

    match project.slug_enum() {
        crate::enums::ProjectSlug::Duitku
        | crate::enums::ProjectSlug::Spnpay
        | crate::enums::ProjectSlug::Stripe
        | crate::enums::ProjectSlug::Paprika
        | crate::enums::ProjectSlug::BankAgi => {
            match crate::services::payment::gateway::create_order_payment(
                project.slug_enum(),
                &project,
                &payload,
                &order,
            )
            .await
            {
                Ok((_order, result)) => {
                    ApiResponse::success(serde_json::json!(result), "Success", 200).into_response()
                }
                Err(error) => failed(&error.message),
            }
        }
        _ => failed("Undefined Project"),
    }
}
