//! `CreateProjectRequest` / `UpdateProjectRequest` (`app/Model/Request/Project`).

/// Body of a project create or update.
///
/// PHP's `UpdateProjectRequest` marks its fields `sometimes`, but
/// `ProjectService::payload()` validates all four as required again, so an
/// update sends the whole form in both apps.
#[laravel::input]
#[validate(anyone)]
pub struct SaveProjectRequest {
    #[validate(required, max_length(255))]
    pub name: String,
    #[validate(required, max_length(50))]
    pub r#type: String,
    #[validate(required, max_length(50))]
    pub slug: String,
    #[validate(required)]
    pub callback: String,
}
