//! Order queries and status transitions (`OrderService` + `OrderHistoryService`).

use crate::enums::OrderStatus;
use crate::models::{Order, OrderHistory};

pub struct OrderService;

impl OrderService {
    /// The newest order with this reference.
    pub async fn latest_by_reference(reference: &str) -> laravel::Result<Option<Order>> {
        crate::repositories::payment::order_repository::OrderRepository::latest_by_reference(reference).await
    }

    /// The newest order with this reference, ordered by id.
    ///
    /// Despite its PHP name (`latestById`) it matches on `reference`, not `id`.
    pub async fn latest_by_id(reference: &str) -> laravel::Result<Option<Order>> {
        crate::repositories::payment::order_repository::OrderRepository::latest_by_id(reference).await
    }

    /// The newest order whose stored gateway value matches, as `findOneByValue`.
    pub async fn find_one_by_value(value: &str) -> laravel::Result<Option<Order>> {
        crate::repositories::payment::order_repository::OrderRepository::find_one_by_value(value).await
    }

    /// The newest order with this reference, created within a window.
    pub async fn find_recent_by_reference(
        reference: &str,
        from: laravel::time::Timestamp,
        to: laravel::time::Timestamp,
    ) -> laravel::Result<Option<Order>> {
        crate::repositories::payment::order_repository::OrderRepository::find_recent_by_reference(
            reference, from, to,
        )
        .await
    }

    /// Record a status transition, as `OrderHistoryRepository::log`.
    pub async fn log_history(
        order: &Order,
        to_status: OrderStatus,
        source: &str,
        description: Option<&str>,
        payload: Option<&serde_json::Value>,
        from_status: Option<OrderStatus>,
    ) -> laravel::Result<OrderHistory> {
        let payload = payload.map(|payload| match payload {
            serde_json::Value::String(text) => serde_json::from_str(text)
                .unwrap_or_else(|_| serde_json::json!({ "raw": text })),
            other => other.clone(),
        });

        laravel::model::create!(OrderHistory {
            id: uuid::Uuid::new_v4().to_string(),
            order_id: order.id.clone(),
            reference: order.reference.clone(),
            from_status: from_status.map(|status| status.as_str().to_owned()),
            to_status: to_status.as_str().to_owned(),
            source: source.to_uppercase(),
            description: description.map(str::to_owned),
            payload,
            created_at: laravel::now(),
        })
        .await
    }

    /// Update an order's status, callback body, and payment method.
    pub async fn apply_callback(
        order: &mut Order,
        status: OrderStatus,
        callback: &serde_json::Value,
        payment_method: Option<&str>,
    ) -> laravel::Result<()> {
        // `update!` writes only the columns that differ from the values the model
        // was loaded with, so the in-memory fields are set from the same values
        // it is given, and never before it.
        let callback = Some(callback.to_string());
        let payment_method = payment_method
            .map(str::to_owned)
            .or_else(|| order.payment_method.clone());

        laravel::model::update!(order {
            status: status,
            callback: callback,
            payment_method: payment_method,
        })
        .await?;

        order.status = Some(status);

        Ok(())
    }
}
