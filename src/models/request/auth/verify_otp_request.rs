//! `VerifyOtpRequest` (`app/Model/Request/Auth`).

/// Body of `POST /api/login/verify-otp`.
#[laravel::input]
#[validate(anyone)]
pub struct VerifyOtpRequest {
    #[validate(required, email)]
    pub email: String,
    #[validate(required, digits(6))]
    pub code: String,
}
