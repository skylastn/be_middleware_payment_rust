//! Users table access (`UserRepository`).

use crate::models::User;

pub struct UserRepository;

impl UserRepository {
    /// The users page: newest first, optionally filtered by text and role.
    pub async fn paginated(
        search: Option<&str>,
        role: Option<crate::enums::UserRole>,
        per_page: u64,
        page: u64,
    ) -> laravel::Result<(u64, Vec<User>)> {
        let mut query = User::query();
        if let Some(search) = search.filter(|search| !search.is_empty()) {
            let pattern = format!("%{search}%");
            query = query.filter(User::name.like(&pattern) | User::email.like(&pattern));
        }
        if let Some(role) = role {
            query = query.filter(User::role.eq(role));
        }

        let total = query.clone().count().await?;
        let rows = query
            .order_by(User::id.desc())
            .offset((page.max(1) - 1) * per_page)
            .limit(per_page)
            .get()
            .await?;

        Ok((total, rows))
    }

    pub async fn find(id: i64) -> laravel::Result<Option<User>> {
        User::find(id).await
    }

    /// Whether another user already uses the address.
    pub async fn email_taken(email: &str, except_id: Option<i64>) -> laravel::Result<bool> {
        Ok(User::query()
            .filter(User::email.eq(email))
            .get()
            .await?
            .into_iter()
            .any(|user| Some(user.id) != except_id))
    }

    pub async fn create(
        name: String,
        email: String,
        password: String,
        role: crate::enums::UserRole,
        access_role_id: Option<i64>,
    ) -> laravel::Result<User> {
        User::query()
            .create()
            .name(name)
            .email(email)
            .password(password)
            .role(role)
            .access_role_id(access_role_id)
            .await
    }

    /// Revoke every token of a user.
    pub async fn revoke_tokens(user_id: i64) -> laravel::Result<()> {
        laravel::db::table("personal_access_tokens")
            .filter(laravel::db::col("tokenable_id").eq(user_id))
            .delete()
            .await?;

        Ok(())
    }
}
