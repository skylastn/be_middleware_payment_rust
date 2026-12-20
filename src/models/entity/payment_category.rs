//! Payment category shown in the checkout UI (`payment_categories`).

use laravel::model::model;
use laravel::time::Timestamp;

#[model]
pub struct PaymentCategory {
    pub id: i64,
    pub key: String,
    pub title: String,
    pub detail: String,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
}
