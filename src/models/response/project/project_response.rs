//! `ProjectResource` (`app/Model/Response/Project`).

use crate::models::Project;

/// The project shape the backoffice consumes.
#[derive(Debug, Clone, serde::Serialize)]
pub struct ProjectResponse {
    pub id: i64,
    pub name: String,
    pub r#type: String,
    pub slug: String,
    pub callback: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub secure: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
}

impl ProjectResponse {
    /// Build the response; credentials are opt-in, for admins.
    pub fn new(project: &Project, include_credentials: bool) -> Self {
        Self {
            id: project.id,
            name: project.name.clone(),
            r#type: project.r#type.clone(),
            slug: project.slug.clone(),
            callback: project.callback.clone(),
            key: include_credentials.then(|| project.key.clone()),
            secure: include_credentials.then(|| project.secure.clone()),
            value: include_credentials.then(|| project.value.clone()),
            created_at: project.created_at.map(crate::support::FormatHelper::format_timestamp),
            updated_at: project.updated_at.map(crate::support::FormatHelper::format_timestamp),
        }
    }
}
