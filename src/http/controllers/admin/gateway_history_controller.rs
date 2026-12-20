//! Live gateway history (`AdminGatewayHistoryController`).

use laravel::http::{Request, Response};
use laravel::prelude::*;

use crate::http::controllers::admin::helpers::{
    not_found, page, per_page, query, 
};
use crate::http::controllers::admin::helpers::failed_with_code;
use crate::models::{PaymentGateway, PaymentRepository, };
use crate::support::ApiResponse;

pub async fn gateway_history(request: Request) -> Response {
    let repository_id = query(&request, "payment_repository_id").or_else(|| query(&request, "repository_id"));

    let repository = match repository_id.as_deref().filter(|id| !id.is_empty() && *id != "all") {
        Some(id) => PaymentRepository::find(id.to_owned()).await.ok().flatten(),
        None => PaymentRepository::query()
            .filter(PaymentRepository::deleted_at.is_null())
            .order_by(PaymentRepository::created_at.desc())
            .first()
            .await
            .ok()
            .flatten(),
    };

    let Some(repository) = repository else {
        return not_found("Payment repository not found");
    };

    let gateway = PaymentGateway::find(repository.payment_gateway_id.clone())
        .await
        .ok()
        .flatten();
    let slug = gateway
        .as_ref()
        .and_then(|gateway| crate::enums::ProjectSlug::try_from_name(&gateway.key))
        .unwrap_or_else(|| crate::enums::ProjectSlug::from_name(&repository.key.clone().unwrap_or_default()));

    let filters = crate::models::response::history::HistoryFilters {
        limit: per_page(&request, 10),
        page: page(&request),
        start_date: query(&request, "start_date").or_else(|| query(&request, "startDate")),
        end_date: query(&request, "end_date").or_else(|| query(&request, "endDate")),
        starting_after: query(&request, "starting_after"),
        ending_before: query(&request, "ending_before"),
    };

    let gateway_key = gateway.as_ref().map(|gateway| gateway.key.clone()).unwrap_or_else(|| String::from("unknown"));
    let gateway_name = gateway
        .as_ref()
        .map(|gateway| gateway.name.clone())
        .unwrap_or_else(|| String::from("Unknown Gateway"));

    match crate::services::GatewayHistoryService::fetch(slug, &repository, &filters).await {
        Ok(result) => {
            let mut body = serde_json::to_value(&result).unwrap_or(serde_json::Value::Null);
            body["repository"] = serde_json::json!({
                "id": repository.id,
                "key": repository.key,
                "gateway": gateway_name,
                "gateway_key": gateway_key,
                "mode": repository.mode.as_str(),
            });

            ApiResponse::success(body, "Success", 200).into_response()
        }
        Err(error) => failed_with_code(&error.message, error.code),
    }
}
