//! Payment gateways (`app/Repository/Payment/PaymentGatewayRepository`).

use crate::models::PaymentGateway;

pub struct PaymentGatewayRepository;

impl PaymentGatewayRepository {
    /// Gateways that are not deleted, newest first, optionally filtered.
    pub async fn paginated(
        search: Option<&str>,
        per_page: u64,
        page: u64,
    ) -> laravel::Result<(u64, Vec<PaymentGateway>)> {
        let mut query = PaymentGateway::query().filter(PaymentGateway::deleted_at.is_null());
        if let Some(search) = search.filter(|search| !search.is_empty()) {
            let pattern = format!("%{search}%");
            query = query.filter(PaymentGateway::key.like(&pattern) | PaymentGateway::name.like(&pattern));
        }

        let total = query.clone().count().await?;
        let rows = query
            .order_by(PaymentGateway::id.desc())
            .offset((page.max(1) - 1) * per_page)
            .limit(per_page)
            .get()
            .await?;

        Ok((total, rows))
    }

    pub async fn find(id: String) -> laravel::Result<Option<PaymentGateway>> {
        PaymentGateway::find(id).await
    }
}
