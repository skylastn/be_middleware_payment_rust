//! Payout gateway identity (`App\Enums\PayoutGateway`).

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, laravel::Enum)]
#[serde(rename_all = "lowercase")]
pub enum PayoutGateway {
    Stripe,
    Duitku,
    Xendit,
    Midtrans,
}

impl PayoutGateway {
    pub const ALL: [Self; 4] = [Self::Stripe, Self::Duitku, Self::Xendit, Self::Midtrans];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Stripe => "stripe",
            Self::Duitku => "duitku",
            Self::Xendit => "xendit",
            Self::Midtrans => "midtrans",
        }
    }

    pub fn values() -> Vec<&'static str> {
        Self::ALL.iter().map(|gateway| gateway.as_str()).collect()
    }

    pub fn from_name(value: &str) -> Option<Self> {
        match value.trim().to_lowercase().as_str() {
            "stripe" => Some(Self::Stripe),
            "duitku" => Some(Self::Duitku),
            "xendit" => Some(Self::Xendit),
            "midtrans" => Some(Self::Midtrans),
            _ => None,
        }
    }
}
