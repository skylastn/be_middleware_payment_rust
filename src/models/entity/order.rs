//! Payment order (`orders`).

use laravel::model::model;
use laravel::numeric::Decimal;
use laravel::time::Timestamp;

use crate::enums::{OrderStatus, PaymentModeType};

#[model]
pub struct Order {
    pub id: String,
    pub payment_repository_id: Option<String>,
    pub r#type: String,
    pub reference: String,
    pub name: Option<String>,
    pub payment_method: Option<String>,
    pub amount: Decimal,
    pub expired_at: Option<Timestamp>,
    pub value: Option<String>,
    pub address: Option<String>,
    pub phone: Option<String>,
    pub status: Option<OrderStatus>,
    pub mode: PaymentModeType,
    pub email: Option<String>,
    pub request: Option<String>,
    pub response: Option<String>,
    pub callback: Option<String>,
    pub url: Option<String>,
    pub return_url: Option<String>,
    pub notes: Option<String>,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
    pub gateway_reference: Option<String>,
    pub gateway_bill_number: Option<String>,
}

impl Order {
    /// Whether the order already reached a final successful state.
    pub fn is_success(&self) -> bool {
        self.status.is_some_and(|status| status.is_success())
    }

    /// The merchant's order id: the reference without its gateway prefix.
    ///
    /// `DUITKU-123-456` becomes `123-456`, and a reference without a dash is
    /// returned unchanged.
    pub fn merchant_order_id(&self) -> String {
        if self.reference.is_empty() {
            return String::new();
        }

        match self.reference.split_once('-') {
            Some((_, rest)) => rest.to_owned(),
            None => self.reference.clone(),
        }
    }

    /// The project type prefix of the reference (`DUITKU` in `DUITKU-123`).
    pub fn reference_prefix(&self) -> &str {
        self.reference.split('-').next().unwrap_or_default()
    }
}
