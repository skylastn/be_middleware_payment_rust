//! Payment methods (`app/Repository/Payment/PaymentMethodRepository`).

use crate::models::PaymentMethod;

pub struct PaymentMethodRepository;

impl PaymentMethodRepository {
    pub async fn total() -> laravel::Result<u64> {
        PaymentMethod::query().count().await
    }

    pub async fn find(id: i64) -> laravel::Result<Option<PaymentMethod>> {
        PaymentMethod::find(id).await
    }
}

