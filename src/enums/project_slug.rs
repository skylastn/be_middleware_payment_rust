//! Payment gateway identity (`App\Enums\ProjectSlug`).

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectSlug {
    Midtrans,
    Xendit,
    Duitku,
    Spnpay,
    Stripe,
    Paprika,
    BankAgi,
}

impl ProjectSlug {
    pub const ALL: [Self; 7] = [
        Self::Midtrans,
        Self::Xendit,
        Self::Duitku,
        Self::Spnpay,
        Self::Stripe,
        Self::Paprika,
        Self::BankAgi,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Midtrans => "midtrans",
            Self::Xendit => "xendit",
            Self::Duitku => "duitku",
            Self::Spnpay => "spnpay",
            Self::Stripe => "stripe",
            Self::Paprika => "paprika",
            Self::BankAgi => "bank_agi",
        }
    }

    pub fn values() -> Vec<&'static str> {
        Self::ALL.iter().map(|slug| slug.as_str()).collect()
    }

    /// Human label, as the PHP `toLabel()` method.
    pub fn to_label(self) -> &'static str {
        match self {
            Self::Midtrans => "Midtrans",
            Self::Xendit => "Xendit",
            Self::Duitku => "Duitku",
            Self::Spnpay => "SPNPay",
            Self::Stripe => "Stripe",
            Self::Paprika => "Paprika",
            Self::BankAgi => "Bank Artha Graha Internasional",
        }
    }

    /// Parse a slug, keeping the PHP fallback: an unknown value becomes Duitku.
    pub fn from_name(value: &str) -> Self {
        match value.trim().to_lowercase().as_str() {
            "midtrans" => Self::Midtrans,
            "xendit" => Self::Xendit,
            "duitku" => Self::Duitku,
            "spnpay" => Self::Spnpay,
            "stripe" => Self::Stripe,
            "paprika" => Self::Paprika,
            "bank_agi" | "agi" | "artha-graha" | "bank-artha-graha" => Self::BankAgi,
            _ => Self::Duitku,
        }
    }

    /// Parse a slug strictly, returning `None` for unknown values.
    pub fn try_from_name(value: &str) -> Option<Self> {
        match value.trim().to_lowercase().as_str() {
            "midtrans" => Some(Self::Midtrans),
            "xendit" => Some(Self::Xendit),
            "duitku" => Some(Self::Duitku),
            "spnpay" => Some(Self::Spnpay),
            "stripe" => Some(Self::Stripe),
            "paprika" => Some(Self::Paprika),
            "bank_agi" | "agi" | "artha-graha" | "bank-artha-graha" => Some(Self::BankAgi),
            _ => None,
        }
    }
}

impl std::fmt::Display for ProjectSlug {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}
