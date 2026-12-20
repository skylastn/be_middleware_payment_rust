//! OTP purpose (`App\Enums\OtpPurpose`).

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OtpPurpose {
    AdminLogin,
}

impl OtpPurpose {
    pub const ALL: [Self; 1] = [Self::AdminLogin];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::AdminLogin => "admin_login",
        }
    }

    pub fn values() -> Vec<&'static str> {
        Self::ALL.iter().map(|purpose| purpose.as_str()).collect()
    }

    pub fn from_name(value: &str) -> Option<Self> {
        match value.trim().to_lowercase().as_str() {
            "admin_login" => Some(Self::AdminLogin),
            _ => None,
        }
    }
}
