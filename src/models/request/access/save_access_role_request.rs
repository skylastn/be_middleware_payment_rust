//! `SaveAccessRoleRequest` (`app/Model/Request/Access`).

/// Body of a role create or update.
#[laravel::input]
#[validate(anyone)]
pub struct SaveAccessRoleRequest {
    #[validate(required, max_length(100))]
    pub name: String,
    #[validate(required, max_length(50))]
    pub key: String,
    pub description: Option<String>,
    pub is_active: Option<bool>,
}
