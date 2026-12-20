//! `OtpRequested`: the answer of an OTP request.

/// The result of a successful OTP request.
#[derive(Debug, Clone, serde::Serialize)]
pub struct OtpRequested {
    pub email: String,
    pub expires_at: String,
    pub ttl_minutes: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
}
