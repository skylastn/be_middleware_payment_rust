//! `OrderResource` (`app/Model/Response/Order`).

/// The order shape the backoffice and merchants consume.
#[derive(Debug, Clone, serde::Serialize)]
pub struct OrderResponse {
    pub id: String,
    pub payment_repository_id: Option<String>,
    pub gateway_reference: Option<String>,
    pub gateway_bill_number: Option<String>,
    pub mode: String,
    pub r#type: String,
    pub reference: String,
    pub name: Option<String>,
    pub payment_method: Option<String>,
    /// The PHP resource casts the decimal to a float.
    pub amount: f64,
    pub value: Option<String>,
    pub status: Option<String>,
    pub url: Option<String>,
    pub return_url: Option<String>,
    pub notes: Option<String>,
    pub address: Option<String>,
    pub phone: Option<String>,
    pub email: Option<String>,
    pub request: Option<String>,
    pub response: Option<String>,
    pub callback: Option<String>,
    pub expired_at: Option<String>,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
}
