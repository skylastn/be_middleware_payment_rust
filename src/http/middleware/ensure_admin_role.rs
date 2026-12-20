//! `EnsureAdminRole` (`app/Http/Middleware/EnsureAdminRole.php`).

use crate::models::User;

/// Rejects users who are not admins, as `EnsureAdminRole` does.
pub struct EnsureAdminRole;

impl laravel::http::Middleware for EnsureAdminRole {
    async fn handle(
        &self,
        request: laravel::http::Request,
        next: laravel::http::Next,
    ) -> laravel::Result<laravel::http::Response> {
        let user: Option<User> = request.user().await?;

        let Some(user) = user else {
            return Err(laravel::abort_with(401, "Unauthenticated."));
        };

        if !user.is_admin() {
            return Err(laravel::abort_with(403, "Admin access required."));
        }

        Ok(next.run(request).await)
    }
}
