//! Dashboard aggregates (`DashboardRepository`).
//!
//! The order figures honour the date range and the repository filter; the
//! entity counts are global, as in the PHP repository.

use crate::models::request::dashboard::OrderWindow;
use crate::models::{Order, PaymentGateway, PaymentMethod, PaymentRepository, Project};

pub struct DashboardRepository;

impl DashboardRepository {
    /// Every order in the window, newest first.
    ///
    /// The dashboard derives its counts from these rows, so one query serves
    /// the totals, the status and mode mixes, and the recent-order card.
    pub async fn orders(window: OrderWindow<'_>) -> laravel::Result<Vec<Order>> {
        let mut query = Order::query()
            .filter(Order::created_at.ge(window.start))
            .filter(Order::created_at.le(window.end));
        if let Some(repository_id) = window.repository_id {
            query = query.filter(Order::payment_repository_id.eq(repository_id));
        }

        query.order_by(Order::created_at.desc()).get().await
    }

    pub async fn count_projects() -> laravel::Result<u64> {
        Project::query().count().await
    }

    pub async fn count_payment_gateways() -> laravel::Result<u64> {
        PaymentGateway::query().count().await
    }

    pub async fn count_payment_repositories() -> laravel::Result<u64> {
        PaymentRepository::query().count().await
    }

    pub async fn count_payment_methods() -> laravel::Result<u64> {
        PaymentMethod::query().count().await
    }

    /// The newest projects, for the project cards.
    pub async fn latest_projects(limit: u64) -> laravel::Result<Vec<Project>> {
        Project::query()
            .order_by(Project::created_at.desc())
            .limit(limit)
            .get()
            .await
    }

    /// The newest repositories, for the repository cards.
    pub async fn latest_payment_repositories(limit: u64) -> laravel::Result<Vec<PaymentRepository>> {
        PaymentRepository::query()
            .filter(PaymentRepository::deleted_at.is_null())
            .order_by(PaymentRepository::created_at.desc())
            .limit(limit)
            .get()
            .await
    }
}
