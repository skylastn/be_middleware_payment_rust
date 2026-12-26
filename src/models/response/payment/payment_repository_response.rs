//! `PaymentRepositoryResource` payload (`app/Model/Response/Payment/PaymentRepository`).

use crate::models::{PaymentGateway, PaymentRepository};

pub async fn repository_payload(
    repository: PaymentRepository,
    include_credentials: bool,
) -> serde_json::Value {
    let gateway = PaymentGateway::find(repository.payment_gateway_id.clone())
        .await
        .ok()
        .flatten()
        .map(crate::models::response::payment::PaymentGatewayResponse::from);

    serde_json::json!({
        "id": repository.id,
        "payment_gateway_id": repository.payment_gateway_id,
        "key": repository.key,
        "mode": repository.mode.as_str(),
        "value": if include_credentials { Some(repository.value) } else { None },
        "payment_gateway": gateway,
        "created_at": repository.created_at.map(crate::support::FormatHelper::format_timestamp),
        "updated_at": repository.updated_at.map(crate::support::FormatHelper::format_timestamp),
    })
}
