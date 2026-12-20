//! Backoffice account (`users`).

use laravel::model::model;
use laravel::time::Timestamp;

use crate::enums::UserRole;

#[model]
pub struct User {
    pub id: i64,
    pub name: String,
    pub email: String,
    pub email_verified_at: Option<Timestamp>,
    #[serde(skip)]
    pub password: String,
    pub role: UserRole,
    pub access_role_id: Option<i64>,
    #[serde(skip)]
    pub remember_token: Option<String>,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
}

impl laravel::auth::Authenticatable for User {
    type Id = i64;

    const LOGIN_FIELD: &'static str = "email";

    fn auth_id(&self) -> i64 {
        self.id
    }

    fn auth_password(&self) -> Option<&laravel::hash::PasswordHash> {
        None
    }

    fn remember_token(&self) -> Option<&str> {
        self.remember_token.as_deref()
    }
}

impl User {
    /// Admins have full access to the backoffice.
    pub fn is_admin(&self) -> bool {
        self.role.is_admin()
    }

    /// Admins always may log in; other users need an active access sub-role.
    pub fn can_access_backoffice(&self) -> bool {
        self.is_admin() || self.has_access_role()
    }

    /// Whether the user has an access sub-role assigned.
    ///
    /// The PHP entity also checks that the role is active; that check lives in
    /// [`crate::services::system::access_service`], which loads the role.
    pub fn has_access_role(&self) -> bool {
        self.access_role_id.is_some()
    }
}
