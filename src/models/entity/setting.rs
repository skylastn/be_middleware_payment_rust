//! Backoffice platform setting (`settings`).

use laravel::model::model;
use laravel::time::Timestamp;

#[model]
pub struct Setting {
    pub id: i64,
    pub key: String,
    pub value: String,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
}
