//! Payment gateways in the backoffice (`PaymentController` gateway actions).

use laravel::http::{Request, Response};
use crate::models::request::payment::CreatePaymentGatewayRequest;
use laravel::prelude::*;

use crate::http::controllers::admin::helpers::{
    failed, not_found, page, per_page, query, validation_failed,
};
use crate::models::response::payment::PaymentGatewayResponse;
use crate::models::PaymentGateway;
use crate::repositories::payment::payment_gateway_repository::PaymentGatewayRepository;
use crate::support::ApiResponse;

pub async fn list_gateways(request: Request) -> Response {
    let per_page = per_page(&request, 10);
    let page = page(&request);
    let search = query(&request, "search");

    match PaymentGatewayRepository::paginated(search.as_deref(), per_page, page).await {
        Ok((total, rows)) => ApiResponse::pagination(
            total,
            per_page,
            page,
            serde_json::json!(rows.into_iter().map(PaymentGatewayResponse::from).collect::<Vec<_>>()),
        )
        .into_response(),
        Err(error) => failed(&error.to_string()),
    }
}

pub async fn create_gateway(request: Request) -> Response {
    let Ok(input) = request.validate::<CreatePaymentGatewayRequest>().await else {
        return validation_failed();
    };

    match PaymentGateway::query()
        .create()
        .key(input.key)
        .name(input.name)
        .description(input.description.unwrap_or_default())
        .await
    {
        Ok(gateway) => ApiResponse::success(
            serde_json::json!(PaymentGatewayResponse::from(gateway)),
            "Success Create Payment Gateway",
            201,
        )
        .into_response(),
        Err(error) => failed(&error.to_string()),
    }
}

pub async fn update_gateway(Params(id): Params<String>, request: Request) -> Response {
    let Ok(input) = request.validate::<CreatePaymentGatewayRequest>().await else {
        return validation_failed();
    };

    let Some(gateway) = PaymentGateway::find(id).await.ok().flatten() else {
        return not_found("Payment Gateway Not Found");
    };

    let mut gateway = gateway;
    let description = input.description.unwrap_or_default();
    match gateway
        .update()
        .key(input.key)
        .name(input.name)
        .description(description)
        .await
    {
        Ok(()) => ApiResponse::success(
            serde_json::json!(PaymentGatewayResponse::from(gateway)),
            "Success",
            200,
        )
        .into_response(),
        Err(error) => failed(&error.to_string()),
    }
}

pub async fn delete_gateway(Params(id): Params<String>) -> Response {
    let Some(gateway) = PaymentGateway::find(id).await.ok().flatten() else {
        return not_found("Payment Gateway Not Found");
    };

    match gateway.delete().await {
        Ok(()) => ApiResponse::success(serde_json::json!(null), "Success Delete Payment Gateway", 200)
            .into_response(),
        Err(error) => failed(&error.to_string()),
    }
}

pub async fn show_gateway(Params(id): Params<String>) -> Response {
    match PaymentGateway::find(id).await.ok().flatten() {
        Some(gateway) => ApiResponse::success(
            serde_json::json!(PaymentGatewayResponse::from(gateway)),
            "Success",
            200,
        )
        .into_response(),
        None => not_found("Payment Gateway Not Found"),
    }
}

