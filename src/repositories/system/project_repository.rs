//! Projects table access (`ProjectRepository`).

use crate::models::Project;

pub struct ProjectRepository;

impl ProjectRepository {
    pub async fn find(id: i64) -> laravel::Result<Option<Project>> {
        Project::find(id).await
    }

    /// Projects visible to `allowed` (`None` is unrestricted), newest first.
    pub async fn paginated(
        search: Option<&str>,
        slug: Option<&str>,
        allowed: Option<Vec<i64>>,
        per_page: u64,
        page: u64,
    ) -> laravel::Result<(u64, Vec<Project>)> {
        let mut query = Project::query();
        if let Some(allowed) = allowed {
            query = query.filter(Project::id.is_in(allowed));
        }
        if let Some(search) = search.filter(|search| !search.is_empty()) {
            let pattern = format!("%{search}%");
            query = query.filter(
                Project::name.like(&pattern)
                    | Project::r#type.like(&pattern)
                    | Project::slug.like(&pattern)
                    | Project::key.like(&pattern)
                    | Project::callback.like(&pattern),
            );
        }
        if let Some(slug) = slug.filter(|slug| !slug.is_empty() && *slug != "all") {
            query = query.filter(Project::slug.eq(slug));
        }

        let total = query.clone().count().await?;
        let rows = query
            .order_by(Project::created_at.desc())
            .offset((page.max(1) - 1) * per_page)
            .limit(per_page)
            .get()
            .await?;

        Ok((total, rows))
    }

    /// Fresh merchant credentials for a project.
    ///
    /// These must never be constants: `value` is the merchant API token, so a
    /// hardcoded one is effectively a public key. Mirrors
    /// `ProjectService::generateCredentials()` in PHP (10/20/60 chars).
    pub fn generate_credentials() -> (String, String, String) {
        (
            crate::support::FormatHelper::random_string(10),
            crate::support::FormatHelper::random_string(20),
            crate::support::FormatHelper::random_string(60),
        )
    }

    /// The shared `TEST` project that UAT and test orders use.
    pub async fn first_test_project() -> laravel::Result<Option<Project>> {
        Project::query()
            .filter(Project::r#type.eq("TEST"))
            .first()
            .await
    }

    /// The project of a merchant type, newest first.
    pub async fn latest_for_type(project_type: &str) -> laravel::Result<Option<Project>> {
        Project::query()
            .filter(Project::r#type.eq(project_type))
            .order_by(Project::id.desc())
            .first()
            .await
    }
}
