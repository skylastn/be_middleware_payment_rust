//! Gateway mode: sandbox or production (`App\Enums\PaymentModeType`).

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, laravel::Enum)]
#[serde(rename_all = "lowercase")]
pub enum PaymentModeType {
    Sandbox,
    Prod,
}

impl Default for PaymentModeType {
    /// Sandbox is the default, as `PaymentModeType::fromName($request->mode) ?? sandbox`.
    fn default() -> Self {
        Self::Sandbox
    }
}

impl PaymentModeType {
    pub const ALL: [Self; 2] = [Self::Sandbox, Self::Prod];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Sandbox => "sandbox",
            Self::Prod => "prod",
        }
    }

    pub fn values() -> Vec<&'static str> {
        Self::ALL.iter().map(|mode| mode.as_str()).collect()
    }

    pub fn from_name(value: Option<&str>) -> Option<Self> {
        match value?.trim().to_lowercase().as_str() {
            "sandbox" => Some(Self::Sandbox),
            "prod" => Some(Self::Prod),
            _ => None,
        }
    }

    pub fn is_production(self) -> bool {
        self == Self::Prod
    }
}
