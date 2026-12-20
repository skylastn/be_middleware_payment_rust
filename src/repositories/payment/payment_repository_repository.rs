//! Payment repositories (`app/Repository/Payment/PaymentRepositoryRepository`).

use crate::models::PaymentRepository;

pub struct PaymentRepositoryRepository;

impl PaymentRepositoryRepository {
    /// Live repositories, newest first, narrowed by `allowed` ids, text, and mode.
    pub async fn paginated(
        search: Option<&str>,
        mode: Option<crate::enums::PaymentModeType>,
        allowed: Option<Vec<String>>,
        per_page: u64,
        page: u64,
    ) -> laravel::Result<(u64, Vec<PaymentRepository>)> {
        let mut query = PaymentRepository::query().filter(PaymentRepository::deleted_at.is_null());
        if let Some(allowed) = allowed {
            query = query.filter(PaymentRepository::id.is_in(allowed));
        }
        if let Some(search) = search.filter(|search| !search.is_empty()) {
            let pattern = format!("%{search}%");
            query = query.filter(
                PaymentRepository::id.like(&pattern)
                    | PaymentRepository::payment_gateway_id.like(&pattern)
                    | laravel::db::col("value").like(&pattern),
            );
        }
        if let Some(mode) = mode {
            query = query.filter(PaymentRepository::mode.eq(mode));
        }

        let total = query.clone().count().await?;
        let rows = query
            .order_by(PaymentRepository::id.desc())
            .offset((page.max(1) - 1) * per_page)
            .limit(per_page)
            .get()
            .await?;

        Ok((total, rows))
    }

    pub async fn find(id: String) -> laravel::Result<Option<PaymentRepository>> {
        PaymentRepository::find(id).await
    }
}
