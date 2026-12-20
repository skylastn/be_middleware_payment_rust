//! Merchant project lookup (`App\Services\System\ProjectService`).

use crate::models::Project;

pub struct ProjectService;

impl ProjectService {
    /// Find the project that owns a merchant `Token` header.
    ///
    /// The PHP middleware caches the lookup in Redis for an hour under
    /// `project:token:{sha256}`; here the row is read directly, which keeps
    /// the same result without a stale-cache failure mode.
    pub async fn find_by_token(token: &str) -> laravel::Result<Option<Project>> {
        Project::first_where(Project::value.eq(token)).await
    }

    /// The project of a request, set by [`AuthenticateProjectToken`].
    ///
    /// [`AuthenticateProjectToken`]: crate::http::middleware::auth::AuthenticateProjectToken
    pub fn from_request(request: &laravel::http::Request) -> Option<&Project> {
        request.extension::<Project>()
    }
}
