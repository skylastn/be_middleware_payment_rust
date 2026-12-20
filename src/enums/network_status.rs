//! `NetworkStatus` (`app/Enums/NetworkType.php` and friends).

use crate::enums::NetworkCode;

/// Human-level outcome derived from a [`NetworkCode`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NetworkStatus {
    Unauthorized,
    Success,
    Error,
}

impl NetworkStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unauthorized => "unauthorized",
            Self::Success => "success",
            Self::Error => "error",
        }
    }

    pub fn from_code(code: NetworkCode) -> Self {
        match code {
            NetworkCode::Success => Self::Success,
            NetworkCode::Unauthorized => Self::Unauthorized,
            NetworkCode::Error => Self::Error,
        }
    }
}
