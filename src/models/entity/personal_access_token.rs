//! Backoffice API token (`personal_access_tokens`).
//!
//! Sanctum stores `sha256(plain_text)` in `token`; the plain text is
//! `{id}|{random}` and is only returned once, when the token is created.

use laravel::model::model;
use laravel::time::Timestamp;

#[model]
pub struct PersonalAccessToken {
    pub id: i64,
    pub tokenable_type: String,
    pub tokenable_id: i64,
    pub name: String,
    #[serde(skip)]
    pub token: String,
    pub abilities: Option<String>,
    pub last_used_at: Option<Timestamp>,
    pub expires_at: Option<Timestamp>,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
}
