//! `CreatePaymentRepositoryRequest` (`app/Model/Request/Payment/PaymentRepository`).

use serde_json::Value;

/// Body of a repository create or update.
#[laravel::input]
#[validate(anyone)]
pub struct CreatePaymentRepositoryRequest {
    pub payment_gateway_id: Option<String>,
    pub key: Option<String>,
    pub mode: Option<String>,
    pub value: Value,
}
