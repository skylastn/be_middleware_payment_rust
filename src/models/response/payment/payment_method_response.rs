//! `PaymentMethodResource` (`app/Model/Response/Payment/PaymentMethod`).

use serde::Serialize;

use crate::models::response::payment::{PaymentCategoryResponse, PaymentGatewayResponse};

#[derive(Debug, Clone, Serialize)]
pub struct PaymentMethodResponse {
    pub id: i64,
    pub key: String,
    pub name: String,
    pub category_id: Option<i64>,
    /// The category key, as the model's `type` append.
    pub r#type: Option<String>,
    pub payment_gateway_id: Option<String>,
    pub payment_gateway: Option<PaymentGatewayResponse>,
    #[serde(rename = "bankCode")]
    pub bank_code: Option<String>,
    pub image: Option<String>,
    pub image_url: Option<String>,
    pub is_active: bool,
    pub category: Option<PaymentCategoryResponse>,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
}
