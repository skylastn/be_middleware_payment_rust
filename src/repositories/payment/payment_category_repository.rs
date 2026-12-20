//! Payment categories (`app/Repository/Payment/PaymentCategoryRepository`).

use crate::models::PaymentCategory;

pub struct PaymentCategoryRepository;

impl PaymentCategoryRepository {
    pub async fn paginated(
        search: Option<&str>,
        per_page: u64,
        page: u64,
    ) -> laravel::Result<(u64, Vec<PaymentCategory>)> {
        let mut query = PaymentCategory::query();
        if let Some(search) = search.filter(|search| !search.is_empty()) {
            let pattern = format!("%{search}%");
            query = query.filter(PaymentCategory::key.like(&pattern) | PaymentCategory::title.like(&pattern));
        }

        let total = query.clone().count().await?;
        let rows = query
            .order_by(PaymentCategory::id.desc())
            .offset((page.max(1) - 1) * per_page)
            .limit(per_page)
            .get()
            .await?;

        Ok((total, rows))
    }

    pub async fn find(id: i64) -> laravel::Result<Option<PaymentCategory>> {
        PaymentCategory::find(id).await
    }
}
