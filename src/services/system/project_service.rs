//! Merchant project lookup (`App\Services\System\ProjectService`).

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::models::Project;
use crate::services::RedisService;

/// Cache TTL for project token lookups (5 minutes).
///
/// Uses a Rust-namespaced key (`rust:project:token:{sha256}`) because the PHP
/// model hides `key`, `secure`, and `value` from JSON serialization, while
/// Rust callers need all fields on the `Project` struct.
const PROJECT_TOKEN_CACHE_TTL: u64 = 300;

#[derive(Serialize, Deserialize)]
struct CachedProject {
    id: i64,
    name: String,
    r#type: String,
    key: String,
    slug: String,
    secure: String,
    value: String,
    callback: String,
    created_at: Option<String>,
    updated_at: Option<String>,
}

impl From<&Project> for CachedProject {
    fn from(project: &Project) -> Self {
        Self {
            id: project.id,
            name: project.name.clone(),
            r#type: project.r#type.clone(),
            key: project.key.clone(),
            slug: project.slug.clone(),
            secure: project.secure.clone(),
            value: project.value.clone(),
            callback: project.callback.clone(),
            created_at: project.created_at.map(|ts| ts.to_string()),
            updated_at: project.updated_at.map(|ts| ts.to_string()),
        }
    }
}

impl From<CachedProject> for Project {
    fn from(cached: CachedProject) -> Self {
        Self {
            id: cached.id,
            name: cached.name,
            r#type: cached.r#type,
            key: cached.key,
            slug: cached.slug,
            secure: cached.secure,
            value: cached.value,
            callback: cached.callback,
            created_at: cached.created_at.and_then(|s| s.parse().ok()),
            updated_at: cached.updated_at.and_then(|s| s.parse().ok()),
            __connection: Default::default(),
        }
    }
}

pub struct ProjectService;

impl ProjectService {
    /// Redis logical cache key for a project token lookup.
    pub fn token_cache_key(token: &str) -> String {
        let digest = hex::encode(Sha256::digest(token.as_bytes()));
        format!("rust:project:token:{digest}")
    }

    /// Find the project that owns a merchant `Token` header.
    ///
    /// Cached in Redis with fail-open fallback to MySQL if Redis is
    /// unavailable. Invalid tokens (`None`) are never cached.
    pub async fn find_by_token(token: &str) -> laravel::Result<Option<Project>> {
        let cache_key = Self::token_cache_key(token);

        if let Ok(Some(cached)) = RedisService::get_json::<CachedProject>(&cache_key).await {
            return Ok(Some(cached.into()));
        }

        let project = Project::first_where(Project::value.eq(token)).await?;

        if let Some(ref found) = project {
            let _ = RedisService::set_json(
                &cache_key,
                &CachedProject::from(found),
                Some(PROJECT_TOKEN_CACHE_TTL),
            )
            .await;
        }

        Ok(project)
    }

    /// The project of a request, set by [`AuthenticateProjectToken`].
    ///
    /// [`AuthenticateProjectToken`]: crate::http::middleware::auth::AuthenticateProjectToken
    pub fn from_request(request: &laravel::http::Request) -> Option<&Project> {
        request.extension::<Project>()
    }
}
