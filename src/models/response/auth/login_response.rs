//! `LoginResult`: the answer of a successful login.

use crate::models::User;

/// The result of a successful login.
#[derive(Debug, Clone, serde::Serialize)]
pub struct LoginResult {
    #[serde(skip)]
    pub user: User,
    pub token: String,
    pub expires_at: String,
    pub ttl_minutes: u64,
}
