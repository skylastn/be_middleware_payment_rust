//! Backoffice dashboard (`DashboardService` + `DashboardRepository`).
//!
//! The date filters default to the current month, and every order statistic
//! honours them; the entity counts (projects, gateways, ...) are global, as in
//! the PHP repository.

use std::collections::BTreeMap;

use crate::enums::{OrderStatus, PaymentModeType, ProjectSlug};
use crate::models::request::dashboard::DashboardFiltersRequest;
use crate::models::response::dashboard::{
    DashboardData, DashboardFilters, DashboardSummary, ModeCount, ProjectCard, RecentOrder,
    RepositoryCard, StatusMix,
};
use crate::models::request::dashboard::OrderWindow;
use crate::repositories::system::dashboard_repository::DashboardRepository;

impl DashboardFiltersRequest {
    /// Parse the query filters, defaulting to the current month.
    pub fn from_query(query: Option<&str>) -> Self {
        let param = |name: &str| {
            query.and_then(|query| {
                url::form_urlencoded::parse(query.as_bytes())
                    .find(|(key, _)| key == name)
                    .map(|(_, value)| value.into_owned())
            })
            .filter(|value| !value.is_empty())
        };

        let now = laravel::now();
        let month_start = now.strftime("%Y-%m-01").to_string();
        let month_end = now.strftime("%Y-%m-31").to_string();

        let start_date = param("start_date").or_else(|| param("startDate")).unwrap_or(month_start);
        let end_date = param("end_date").or_else(|| param("endDate")).unwrap_or(month_end);
        let payment_repository_id = param("payment_repository_id").or_else(|| param("paymentRepositoryId"));

        let start = day_bound(&start_date, false).unwrap_or_else(|| now.timestamp());
        let end = day_bound(&end_date, true).unwrap_or_else(|| now.timestamp());

        Self {
            start,
            end,
            start_date,
            end_date,
            payment_repository_id,
        }
    }
}

/// Parse a date and take its start or end of day, in UTC.
fn day_bound(value: &str, is_end: bool) -> Option<laravel::time::Timestamp> {
    let date = if value.len() == 10 {
        value.parse::<jiff::civil::Date>().ok()
    } else {
        // A full date-time keeps its own time.
        if let Ok(timestamp) = value.parse::<jiff::Timestamp>() {
            return Some(timestamp);
        }
        value.split(' ').next().and_then(|date| date.parse().ok())
    }?;

    let time = if is_end {
        jiff::civil::Time::new(23, 59, 59, 999_999_999).unwrap_or_default()
    } else {
        jiff::civil::Time::midnight()
    };

    jiff::civil::DateTime::from_parts(date, time)
        .to_zoned_datetime(crate::support::FormatHelper::app_timezone())
        .ok()
        .map(|zoned| zoned.timestamp())
}

pub struct DashboardService;

impl DashboardService {
    /// Every number and card of the dashboard.
    pub async fn monitoring_data(filters: &DashboardFiltersRequest) -> laravel::Result<DashboardData> {
        let repository_id = filters
            .payment_repository_id
            .as_deref()
            .filter(|id| *id != "all");

        let orders = DashboardRepository::orders(OrderWindow {
            start: filters.start,
            end: filters.end,
            repository_id,
        })
        .await?;

        let total_orders = orders.len() as i64;

        // Group by status and mode, in one pass.
        let mut status_counts: BTreeMap<String, i64> = BTreeMap::new();
        let mut mode_counts: BTreeMap<String, i64> = BTreeMap::new();
        for order in &orders {
            let status = order
                .status
                .map(|status| status.as_str().to_owned())
                .unwrap_or_else(|| OrderStatus::Pending.as_str().to_owned());
            *status_counts.entry(status).or_default() += 1;
            *mode_counts.entry(order.mode.as_str().to_owned()).or_default() += 1;
        }

        let success_total = status_counts.get(OrderStatus::Success.as_str()).copied().unwrap_or(0);
        let pending_total = status_counts.get(OrderStatus::Pending.as_str()).copied().unwrap_or(0);
        let failed_total: i64 = status_counts
            .iter()
            .filter(|(status, _)| {
                OrderStatus::from_name(Some(status)).is_some_and(|status| status.is_failed())
            })
            .map(|(_, count)| *count)
            .sum();
        let total_statuses = status_counts.values().sum::<i64>().max(1) as f64;

        let summary = DashboardSummary {
            orders: total_orders,
            paid_orders: success_total,
            pending_orders: pending_total,
            failed_orders: failed_total,
            projects: DashboardRepository::count_projects().await? as i64,
            payment_gateways: DashboardRepository::count_payment_gateways().await? as i64,
            payment_repositories: DashboardRepository::count_payment_repositories().await? as i64,
            payment_methods: DashboardRepository::count_payment_methods().await? as i64,
        };

        let status_mix = StatusMix {
            success: success_total,
            pending: pending_total,
            failed_expired: failed_total,
            success_deg: round2(success_total as f64 / total_statuses * 360.0),
            pending_deg: round2(pending_total as f64 / total_statuses * 360.0),
        };

        let recent_orders: Vec<RecentOrder> = orders
            .iter()
            .take(12)
            .map(|order| {
                let status = order.status.unwrap_or(OrderStatus::Pending);
                RecentOrder {
                    reference: order.reference.clone(),
                    r#type: order.r#type.clone(),
                    payment_method: order.payment_method.clone().unwrap_or_else(|| String::from("-")),
                    status: status.as_str().to_owned(),
                    status_class: if status.is_success() {
                        String::from("success")
                    } else if status.is_failed() {
                        String::from("danger")
                    } else {
                        String::from("warning")
                    },
                    mode: order.mode.as_str().to_owned(),
                    created_at: order
                        .created_at
                        .map(|timestamp| timestamp.strftime("%Y-%m-%d %H:%M").to_string()),
                }
            })
            .collect();

        let projects: Vec<ProjectCard> = DashboardRepository::latest_projects(8)
            .await?
            .into_iter()
            .map(|project| ProjectCard {
                name: project.name,
                r#type: project.r#type,
                slug: ProjectSlug::from_name(&project.slug).as_str().to_owned(),
                callback: project.callback,
            })
            .collect();

        let repositories: Vec<RepositoryCard> = DashboardRepository::latest_payment_repositories(100)
            .await?
            .into_iter()
            .map(|repository| {
                let mode = repository.mode.as_str().to_owned();
                RepositoryCard {
                    id: repository.id,
                    gateway: String::from("Unknown gateway"),
                    mode,
                }
            })
            .collect();

        Ok(DashboardData {
            summary,
            status_counts,
            status_mix,
            mode_counts: mode_counts
                .into_iter()
                .map(|(mode, total)| ModeCount { mode, total })
                .collect(),
            recent_orders,
            projects,
            repositories,
            filters: DashboardFilters {
                start_date: filters.start_date.clone(),
                end_date: filters.end_date.clone(),
                payment_repository_id: filters.payment_repository_id.clone(),
            },
            updated_at: laravel::now().strftime("%Y-%m-%d %H:%M").to_string(),
        })
    }
}

/// Round to two decimals, as PHP's `round($value, 2)`.
fn round2(value: f64) -> f64 {
    (value * 100.0).round() / 100.0
}

/// The mode value, or `UNKNOWN`.
pub fn mode_value(mode: Option<PaymentModeType>) -> String {
    mode.map(|mode| mode.as_str().to_owned())
        .unwrap_or_else(|| String::from("UNKNOWN"))
}
