//! Merchant project (`projects`).

use laravel::model::model;
use laravel::time::Timestamp;

use crate::enums::ProjectSlug;

#[model]
pub struct Project {
    pub id: i64,
    pub name: String,
    pub r#type: String,
    #[serde(skip)]
    pub key: String,
    pub slug: String,
    #[serde(skip)]
    pub secure: String,
    #[serde(skip)]
    pub value: String,
    pub callback: String,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
}

impl Project {
    /// Gateway slug of the project.
    pub fn slug_enum(&self) -> ProjectSlug {
        ProjectSlug::from_name(&self.slug)
    }
}
