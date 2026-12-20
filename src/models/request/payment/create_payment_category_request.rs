//! `CreatePaymentCategoryRequest` (`app/Model/Request/Payment/PaymentCategory`).

/// Body of a category create or update.
#[laravel::input]
#[validate(anyone)]
pub struct CreatePaymentCategoryRequest {
    #[validate(required, max_length(50))]
    pub key: String,
    #[validate(required, max_length(255))]
    pub title: String,
    pub detail: Option<String>,
}
