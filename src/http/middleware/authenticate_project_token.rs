//! `AuthenticateProjectToken` (`app/Http/Middleware/AuthenticateProjectToken.php`).


/// Authenticates a merchant project by its `Token` header.
pub struct AuthenticateProjectToken;

impl laravel::http::Middleware for AuthenticateProjectToken {
    async fn handle(
        &self,
        mut request: laravel::http::Request,
        next: laravel::http::Next,
    ) -> laravel::Result<laravel::http::Response> {
        let Some(token) = request.header("Token").map(str::to_owned) else {
            return Err(laravel::abort_with(401, "Unauthorized: Missing Token header"));
        };

        let Some(project) = crate::services::system::project_service::ProjectService::find_by_token(&token).await? else {
            return Err(laravel::abort_with(401, "Unauthorized: Invalid Token"));
        };

        request.extensions_mut().insert(project);

        Ok(next.run(request).await)
    }
}
