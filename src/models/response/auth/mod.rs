//! Backoffice auth response shapes.

pub mod login_response;
pub mod otp_requested_response;

pub use login_response::LoginResult;
pub use otp_requested_response::OtpRequested;
