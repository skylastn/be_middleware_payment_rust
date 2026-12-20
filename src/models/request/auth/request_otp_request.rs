//! `RequestOtpRequest` (`app/Model/Request/Auth`).

/// Body of `POST /api/login/request-otp`.
#[laravel::input]
#[validate(anyone)]
pub struct RequestOtpRequest {
    #[validate(required, email)]
    pub email: String,
}
