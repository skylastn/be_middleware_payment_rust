//! `PaymentGatewayResource` (`app/Model/Response/Payment/PaymentGateway`).

use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct PaymentGatewayResponse {
    pub id: String,
    pub key: String,
    pub name: String,
    pub description: String,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
}
