//! Auth request bodies (`app/Model/Request/Auth`).

pub mod request_otp_request;
pub mod verify_otp_request;

pub use request_otp_request::RequestOtpRequest;
pub use verify_otp_request::VerifyOtpRequest;
