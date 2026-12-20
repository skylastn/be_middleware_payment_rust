//! A payout request from the merchant (`PayoutService`).

use crate::enums::{PaymentModeType, PayoutGateway};

/// A payout request from the merchant.
#[derive(Debug, Clone)]
pub struct PayoutRequest {
    pub amount: f64,
    pub currency: String,
    pub gateway: PayoutGateway,
    pub mode: PaymentModeType,
    pub bank_details: serde_json::Value,
    pub caller_reference: Option<String>,
    pub callback_url: Option<String>,
}
