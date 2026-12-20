//! Payout request (`payouts`).

use laravel::model::model;
use laravel::numeric::Decimal;
use laravel::time::Timestamp;

use crate::enums::PayoutGateway;

#[model]
pub struct Payout {
    pub id: String,
    pub amount: Decimal,
    pub currency: String,
    pub gateway: PayoutGateway,
    pub status: String,
    pub reference: String,
    pub internal_id: Option<String>,
    pub request: Option<String>,
    pub response: Option<String>,
    pub callback: Option<String>,
    pub completed_at: Option<Timestamp>,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
}
