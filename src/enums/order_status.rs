//! Order status (`App\Enums\OrderStatus`).

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, laravel::Enum)]
#[serde(rename_all = "UPPERCASE")]
pub enum OrderStatus {
    Pending,
    Success,
    Failed,
    Expired,
}

impl OrderStatus {
    pub const ALL: [Self; 4] = [Self::Pending, Self::Success, Self::Failed, Self::Expired];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "PENDING",
            Self::Success => "SUCCESS",
            Self::Failed => "FAILED",
            Self::Expired => "EXPIRED",
        }
    }

    pub fn values() -> Vec<&'static str> {
        Self::ALL.iter().map(|status| status.as_str()).collect()
    }

    /// Parse a status or one of its gateway aliases.
    ///
    /// Gateway callbacks send their own vocabulary (`settlement`, `capture`,
    /// `deny`, ...), so the aliases match the PHP implementation exactly.
    pub fn from_name(value: Option<&str>) -> Option<Self> {
        let value = value?;

        match value.to_uppercase().as_str() {
            "PENDING" => Some(Self::Pending),
            "FAILED" => Some(Self::Failed),
            "SUCCESS" => Some(Self::Success),
            "EXPIRED" | "EXPIRE" => Some(Self::Expired),
            "PAID" | "SETTLEMENT" | "SETTLED" | "CAPTURE" => Some(Self::Success),
            "DENY" | "DENIED" | "CANCEL" | "CANCELED" | "CANCELLED" | "VOIDED" => Some(Self::Failed),
            _ => None,
        }
    }

    pub fn is_success(self) -> bool {
        self == Self::Success
    }

    pub fn is_failed(self) -> bool {
        matches!(self, Self::Failed | Self::Expired)
    }
}

impl std::fmt::Display for OrderStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}
