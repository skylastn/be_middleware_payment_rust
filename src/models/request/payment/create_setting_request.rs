//! `CreateSettingRequest` (`app/Model/Request/Payment/Setting`).

/// Body of a setting create or update.
#[laravel::input]
#[validate(anyone)]
pub struct CreateSettingRequest {
    #[validate(required, max_length(100))]
    pub key: String,
    #[validate(required)]
    pub value: String,
}
