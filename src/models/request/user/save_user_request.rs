//! `SaveUserRequest` (`app/Model/Request/User`).

/// Body of a user create or update.
#[laravel::input]
#[validate(anyone)]
pub struct SaveUserRequest {
    #[validate(required, max_length(255))]
    pub name: String,
    #[validate(required, email, max_length(255))]
    pub email: String,
    pub password: Option<String>,
    pub role: Option<String>,
    pub access_role_id: Option<i64>,
}
