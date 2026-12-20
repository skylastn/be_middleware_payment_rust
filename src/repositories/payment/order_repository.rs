//! Orders table access (`OrderRepository`).

use crate::models::Order;

pub struct OrderRepository;

impl OrderRepository {
    pub async fn find(id: String) -> laravel::Result<Option<Order>> {
        Order::find(id).await
    }

    /// The newest order with this reference, by creation time.
    pub async fn latest_by_reference(reference: &str) -> laravel::Result<Option<Order>> {
        Order::query()
            .filter(Order::reference.eq(reference))
            .order_by(Order::created_at.desc())
            .first()
            .await
    }

    /// The newest order with this reference, by id.
    ///
    /// Despite its PHP name (`latestById`) it matches on `reference`, not `id`.
    pub async fn latest_by_id(reference: &str) -> laravel::Result<Option<Order>> {
        Order::query()
            .filter(Order::reference.eq(reference))
            .order_by(Order::id.desc())
            .first()
            .await
    }

    /// The newest order whose stored gateway value matches, as `findOneByValue`.
    pub async fn find_one_by_value(value: &str) -> laravel::Result<Option<Order>> {
        Order::query()
            .filter(Order::value.eq(value))
            .order_by(Order::id.desc())
            .first()
            .await
    }

    /// The newest order with this reference, created within a window.
    pub async fn find_recent_by_reference(
        reference: &str,
        from: laravel::time::Timestamp,
        to: laravel::time::Timestamp,
    ) -> laravel::Result<Option<Order>> {
        Order::query()
            .filter(Order::reference.eq(reference))
            .filter(Order::created_at.ge(from))
            .filter(Order::created_at.le(to))
            .order_by(Order::created_at.desc())
            .first()
            .await
    }

    /// The newest order of a project type with this reference.
    pub async fn latest_by_reference_and_type(
        reference: &str,
        project_type: &str,
    ) -> laravel::Result<Option<Order>> {
        Order::query()
            .filter(Order::reference.eq(reference))
            .filter(Order::r#type.eq(project_type))
            .order_by(Order::created_at.desc())
            .first()
            .await
    }
}
