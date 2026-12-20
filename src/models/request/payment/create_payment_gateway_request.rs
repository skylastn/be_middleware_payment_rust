//! `CreatePaymentGatewayRequest` (`app/Model/Request/Payment/PaymentGateway`).

/// Body of a gateway create or update.
#[laravel::input]
#[validate(anyone)]
pub struct CreatePaymentGatewayRequest {
    #[validate(required, max_length(50))]
    pub key: String,
    #[validate(required, max_length(255))]
    pub name: String,
    pub description: Option<String>,
}
