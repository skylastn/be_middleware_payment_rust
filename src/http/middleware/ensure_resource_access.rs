//! `EnsureResourceAccess` (`app/Http/Middleware/EnsureResourceAccess.php`).

use crate::enums::AccessResource;
use crate::models::User;
use crate::services::system::access_service::AccessService;

/// Checks a resource permission, as `EnsureResourceAccess` does.
///
/// The ability is fixed at construction, since route middleware takes its
/// parameters as fields rather than as strings.
pub struct EnsureResourceAccess {
    pub resource: AccessResource,
    pub write: bool,
}

impl EnsureResourceAccess {
    /// Read access to `resource`.
    pub const fn read(resource: AccessResource) -> Self {
        Self { resource, write: false }
    }

    /// Write access to `resource`.
    pub const fn write(resource: AccessResource) -> Self {
        Self { resource, write: true }
    }
}

impl laravel::http::Middleware for EnsureResourceAccess {
    async fn handle(
        &self,
        request: laravel::http::Request,
        next: laravel::http::Next,
    ) -> laravel::Result<laravel::http::Response> {
        let user: Option<User> = request.user().await?;

        let Some(user) = user else {
            return Err(laravel::abort_with(401, "Unauthenticated."));
        };

        let allowed = if self.write {
            AccessService::can_write(Some(&user), self.resource).await?
        } else {
            AccessService::can_read(Some(&user), self.resource).await?
        };

        if !allowed {
            let ability = if self.write { "write" } else { "read" };

            return Err(laravel::abort_with(
                403,
                format!("You do not have {ability} access to {}.", self.resource.label()),
            ));
        }

        Ok(next.run(request).await)
    }
}
