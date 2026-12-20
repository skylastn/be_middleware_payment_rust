//! One stored OTP (`AdminOtpRepository`).

use serde::{Deserialize, Serialize};

/// One stored OTP.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct StoredOtp {
    pub code_hash: String,
    #[serde(default)]
    pub attempts: u32,
}
