//! Access scope of a permission (`App\Enums\AccessScope`).

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, laravel::Enum)]
#[serde(rename_all = "lowercase")]
pub enum AccessScope {
    All,
    Selected,
    None,
}

impl AccessScope {
    pub const ALL_VALUES: [Self; 3] = [Self::All, Self::Selected, Self::None];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Selected => "selected",
            Self::None => "none",
        }
    }

    pub fn values() -> Vec<&'static str> {
        Self::ALL_VALUES.iter().map(|scope| scope.as_str()).collect()
    }

    pub fn from_name(value: &str) -> Option<Self> {
        match value.trim().to_lowercase().as_str() {
            "all" | "full" | "*" => Some(Self::All),
            "selected" | "specific" | "some" => Some(Self::Selected),
            "none" | "deny" | "denied" | "off" | "false" | "0" => Some(Self::None),
            _ => None,
        }
    }

    pub fn is_all(self) -> bool {
        self == Self::All
    }

    pub fn is_selected(self) -> bool {
        self == Self::Selected
    }

    pub fn is_none(self) -> bool {
        self == Self::None
    }
}
