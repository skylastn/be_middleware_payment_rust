//! `CreatePaymentMethodRequest` (`app/Model/Request/Payment/PaymentMethod`).

/// Body of a method create or update.
#[laravel::input]
#[validate(anyone)]
pub struct CreatePaymentMethodRequest {
    pub key: Option<String>,
    pub name: Option<String>,
    pub category_id: Option<i64>,
    pub payment_gateway_id: Option<String>,
    #[serde(rename = "bankCode")]
    pub bank_code: Option<String>,
    pub image: Option<String>,
    pub is_active: Option<bool>,
}
