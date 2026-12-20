//! `PaymentCategoryResource` (`app/Model/Response/Payment/PaymentCategory`).

use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct PaymentCategoryResponse {
    pub id: i64,
    pub key: String,
    pub title: String,
    pub detail: String,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
}
