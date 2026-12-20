//! Payment channel, such as BCA VA or QRIS (`payment_methods`).

use laravel::model::model;
use laravel::time::Timestamp;

#[model]
pub struct PaymentMethod {
    pub id: i64,
    pub key: String,
    pub category_id: Option<i64>,
    pub payment_gateway_id: Option<String>,
    pub image: Option<String>,
    pub name: String,
    #[column("bankCode")]
    pub bank_code: Option<String>,
    pub is_active: bool,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
}
