//! Surcharge handling mode (`App\Enums\SurchargeMode`).

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SurchargeMode {
    None,
    MiddlewareCalc,
    StripeAutomatic,
}

impl SurchargeMode {
    pub const ALL: [Self; 3] = [Self::None, Self::MiddlewareCalc, Self::StripeAutomatic];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::MiddlewareCalc => "middleware_calc",
            Self::StripeAutomatic => "stripe_automatic",
        }
    }

    pub fn values() -> Vec<&'static str> {
        Self::ALL.iter().map(|mode| mode.as_str()).collect()
    }

    pub fn from_name(value: Option<&str>) -> Option<Self> {
        match value?.trim().to_lowercase().as_str() {
            "none" | "off" | "disable" | "disabled" | "0" | "false" => Some(Self::None),
            "middleware_calc" | "middleware" | "calc" | "gross_up" | "grossup" => Some(Self::MiddlewareCalc),
            "stripe_automatic" | "stripe" | "automatic" | "auto" => Some(Self::StripeAutomatic),
            _ => None,
        }
    }

    pub fn is_middleware_calc(self) -> bool {
        self == Self::MiddlewareCalc
    }

    pub fn is_stripe_automatic(self) -> bool {
        self == Self::StripeAutomatic
    }

    pub fn is_none(self) -> bool {
        self == Self::None
    }
}
