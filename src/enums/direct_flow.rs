//! Stripe direct-flow mode (`App\Enums\DirectFlow`).

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DirectFlow {
    Direct,
    Card,
    CreditCard,
    DirectCard,
    PaymentIntent,
}

impl DirectFlow {
    pub const ALL: [Self; 5] = [
        Self::Direct,
        Self::Card,
        Self::CreditCard,
        Self::DirectCard,
        Self::PaymentIntent,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Direct => "direct",
            Self::Card => "card",
            Self::CreditCard => "credit_card",
            Self::DirectCard => "direct_card",
            Self::PaymentIntent => "payment_intent",
        }
    }

    pub fn values() -> Vec<&'static str> {
        Self::ALL.iter().map(|flow| flow.as_str()).collect()
    }

    /// Parse a flow value or one of the legacy aliases.
    pub fn from_name(value: &str) -> Option<Self> {
        match value.trim().to_lowercase().as_str() {
            "direct" => Some(Self::Direct),
            "card" => Some(Self::Card),
            "credit_card" | "creditcard" => Some(Self::CreditCard),
            "direct_card" => Some(Self::DirectCard),
            "payment_intent" | "paymentintent" | "intent" => Some(Self::PaymentIntent),
            _ => None,
        }
    }

    /// Whether the value should trigger the direct card / PaymentIntent flow.
    pub fn is_direct(value: &str) -> bool {
        Self::from_name(value).is_some()
    }
}
