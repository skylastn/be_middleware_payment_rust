//! Bearer-token authentication for the backoffice (`auth:sanctum`).
//!
//! Implements Laravel's [`RequestGuard`] over the Sanctum token table, so
//! both `Authenticate::via::<SanctumGuard>()` and `Authenticated<User>`
//! work exactly as they would with a session guard.

use laravel::auth::RequestGuard;
use laravel::http::Request;

use crate::models::User;
use crate::services::system::token_service::TokenService;

pub struct SanctumGuard;

impl RequestGuard for SanctumGuard {
    type User = User;

    async fn user(&self, request: &Request) -> laravel::Result<Option<User>> {
        let Some(plain) = request.bearer_token() else {
            return Ok(None);
        };

        let Some(token) = TokenService::find_valid(plain).await? else {
            return Ok(None);
        };

        let Some(user) = User::find(token.tokenable_id).await? else {
            return Ok(None);
        };

        TokenService::touch(&token).await?;

        Ok(Some(user))
    }
}
