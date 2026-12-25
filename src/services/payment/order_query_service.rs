//! Order listing and summaries (`OrderService` + `OrderRepository`).
//!
//! The filters mirror the PHP implementation exactly, including its quirks:
//! `hour` fills both time bounds, `start_time`/`end_time` are normalized to
//! `HH:MM:SS`, and a reversed window matches either side instead of nothing.

use std::collections::BTreeMap;

use laravel::numeric::Decimal;

use crate::models::request::payment::OrderFilters;
use crate::models::response::order::{OrderSummary, StatusSummary};
use crate::models::Order;

impl OrderFilters {
    /// The effective time window, after the PHP normalization.
    pub fn time_window(&self) -> (Option<String>, Option<String>) {
        let mut start_time = self.start_time.clone();
        let mut end_time = self.end_time.clone();

        if let Some(hour) = self.hour.as_deref().filter(|hour| !hour.is_empty())
            && start_time.is_none()
            && end_time.is_none()
        {
            match hour.split_once('-') {
                Some((start, end)) => {
                    start_time = Some(start.trim().to_owned());
                    end_time = Some(end.trim().to_owned());
                }
                None => {
                    start_time = Some(hour.to_owned());
                    end_time = Some(hour.to_owned());
                }
            }
        }

        let start = start_time
            .as_deref()
            .filter(|value| !value.is_empty())
            .map(|value| normalize_time(value, false));
        let end = end_time
            .as_deref()
            .filter(|value| !value.is_empty())
            .map(|value| normalize_time(value, true));

        (start, end)
    }
}

/// Normalize a time filter to `HH:MM:SS`, as `normalizeTime` does.
pub fn normalize_time(value: &str, is_end: bool) -> String {
    let value = value.trim();

    if let Ok(hour) = value.parse::<i64>() {
        return format!("{hour:02}:{}", if is_end { "59:59" } else { "00:00" });
    }

    let parts: Vec<&str> = value.split(':').collect();
    match parts.as_slice() {
        [hour, minute] if hour.parse::<u32>().is_ok() && minute.parse::<u32>().is_ok() => {
            format!(
                "{:02}:{:02}:{}",
                hour.parse::<u32>().unwrap_or_default(),
                minute.parse::<u32>().unwrap_or_default(),
                if is_end { "59" } else { "00" }
            )
        }
        [hour, minute, second] => format!(
            "{:02}:{:02}:{:02}",
            hour.parse::<u32>().unwrap_or_default(),
            minute.parse::<u32>().unwrap_or_default(),
            second.parse::<u32>().unwrap_or_default()
        ),
        _ => value.to_owned(),
    }
}

/// Split a comma separated email filter into unique, trimmed addresses.
pub fn parse_email_list(email: &str) -> Vec<String> {
    let mut emails: Vec<String> = Vec::new();
    for item in email.split(',') {
        let item = item.trim();
        if !item.is_empty() && !emails.iter().any(|existing| existing == item) {
            emails.push(item.to_owned());
        }
    }

    emails
}

/// Whether a filter value means "no filter", as PHP's `$x !== 'all'`.
fn active(value: &Option<String>) -> Option<&str> {
    value.as_deref().filter(|value| !value.is_empty() && *value != "all")
}

/// Orders matching the filters, newest first.
pub struct OrderQueryService;

impl OrderQueryService {
    /// Orders matching the filters, newest first.
    pub async fn filtered_orders(filters: &OrderFilters) -> laravel::Result<Vec<Order>> {
        filtered_orders(filters).await
    }

    /// One page of the filtered orders with the total count.
    pub async fn paginated_orders(filters: &OrderFilters) -> laravel::Result<(u64, Vec<Order>)> {
        paginated_orders(filters).await
    }

    /// The aggregate of the filtered orders.
    pub async fn summarize(filters: &OrderFilters) -> laravel::Result<OrderSummary> {
        summarize(filters).await
    }
}

pub async fn filtered_orders(filters: &OrderFilters) -> laravel::Result<Vec<Order>> {
    let query = filtered_query(filters).await?;

    query.order_by(Order::created_at.desc()).get().await
}

/// One page of the filtered orders with the total count.
pub async fn paginated_orders(filters: &OrderFilters) -> laravel::Result<(u64, Vec<Order>)> {
    let query = filtered_query(filters).await?;
    let total = query.clone().count().await?;

    let rows = query
        .order_by(Order::created_at.desc())
        .offset((filters.page.max(1) - 1) * filters.per_page)
        .limit(filters.per_page)
        .get()
        .await?;

    Ok((total, rows))
}

/// The aggregate of the filtered orders, computed directly in SQL so large
/// result sets are never loaded into memory.
pub async fn summarize(filters: &OrderFilters) -> laravel::Result<OrderSummary> {
    #[derive(Debug, laravel::db::FromRow)]
    struct StatusAggregateRow {
        status: Option<String>,
        total_count: i64,
        total_amount: Decimal,
    }

    let rows: Vec<StatusAggregateRow> = apply_order_filters(laravel::db::table("orders"), filters)
        .select((
            laravel::db::col("status"),
            laravel::db::raw!("COUNT(*) AS total_count"),
            laravel::db::raw!("COALESCE(SUM(amount), 0) AS total_amount"),
        ))
        .group_by([laravel::db::col("status")])
        .get()
        .await?;

    let mut total_orders = 0_i64;
    let mut total_amount = Decimal::from(0_i64);
    let mut breakdown: BTreeMap<String, StatusSummary> = BTreeMap::new();

    for row in rows {
        total_orders += row.total_count;
        total_amount += row.total_amount.clone();

        let key = row
            .status
            .as_deref()
            .filter(|status| !status.is_empty())
            .unwrap_or("UNKNOWN")
            .to_owned();
        let entry = breakdown.entry(key).or_default();
        entry.count += row.total_count;
        entry.amount += row.total_amount;
    }

    let average_amount = if total_orders > 0 {
        total_amount.clone() / Decimal::from(total_orders)
    } else {
        Decimal::from(0_i64)
    };

    Ok(OrderSummary {
        total_orders,
        total_amount,
        average_amount,
        status_breakdown: breakdown,
    })
}

/// Build the filtered query, porting `filteredQuery`.
async fn filtered_query(filters: &OrderFilters) -> laravel::Result<laravel::db::Builder<Order>> {
    Ok(apply_order_filters(Order::query(), filters))
}

fn apply_order_filters<M>(
    mut query: laravel::db::Builder<M>,
    filters: &OrderFilters,
) -> laravel::db::Builder<M> {
    if let Some(search) = filters.search.as_deref().filter(|search| !search.is_empty()) {
        let pattern = format!("%{search}%");
        query = query.filter(
            laravel::db::col("reference").like(&pattern)
                | laravel::db::col("id").like(&pattern)
                | laravel::db::col("name").like(&pattern)
                | laravel::db::col("payment_method").like(&pattern)
                | laravel::db::col("type").like(&pattern)
                | laravel::db::col("email").like(&pattern)
                | laravel::db::col("phone").like(&pattern)
                | laravel::db::col("notes").like(&pattern),
        );
    }

    if let Some(mode) = active(&filters.mode)
        && let Some(mode) = crate::enums::PaymentModeType::from_name(Some(mode))
    {
        query = query.filter(laravel::db::col("mode").eq(mode));
    }

    if let Some(status) = active(&filters.status)
        && let Some(status) = crate::enums::OrderStatus::from_name(Some(status))
    {
        query = query.filter(laravel::db::col("status").eq(status));
    }

    if let Some(order_type) = active(&filters.r#type) {
        query = query.filter(laravel::db::col("type").eq(order_type));
    }

    if let Some(repository_id) = active(&filters.payment_repository_id) {
        query = query.filter(laravel::db::col("payment_repository_id").eq(repository_id));
    }

    if let Some(allowed) = &filters.allowed_repository_ids {
        query = query.filter(laravel::db::col("payment_repository_id").is_in(allowed.clone()));
    }

    if let Some(email) = &filters.email {
        let emails = parse_email_list(email);
        if !emails.is_empty() {
            let lowered: Vec<String> = emails.iter().map(|email| email.to_lowercase()).collect();
            query = query.filter(laravel::db::raw!("LOWER(email) IN ({...lowered})"));
        }
    }

    if let Some(start_date) = filters.start_date.as_deref().filter(|value| !value.is_empty())
        && let Some(timestamp) = parse_date_bound(start_date, false)
    {
        query = query.filter(laravel::db::col("created_at").ge(timestamp));
    }

    if let Some(end_date) = filters.end_date.as_deref().filter(|value| !value.is_empty())
        && let Some(timestamp) = parse_date_bound(end_date, true)
    {
        query = query.filter(laravel::db::col("created_at").le(timestamp));
    }

    let postgres = laravel::db::default_connection()
        .map(|connection| connection.driver() == laravel::db::Driver::Postgres)
        .unwrap_or(false);
    let time_cond = |op: &'static str, value: &str| {
        let value = value.to_owned();
        match (postgres, op) {
            (true, ">=") => laravel::db::raw!("CAST(created_at AS TIME) >= CAST({value} AS TIME)"),
            (true, _) => laravel::db::raw!("CAST(created_at AS TIME) <= CAST({value} AS TIME)"),
            (false, ">=") => laravel::db::raw!("TIME(created_at) >= {value}"),
            (false, _) => laravel::db::raw!("TIME(created_at) <= {value}"),
        }
    };

    let (start, end) = filters.time_window();
    match (start, end) {
        (Some(start), Some(end)) if start <= end => {
            query = query
                .filter(time_cond(">=", &start))
                .filter(time_cond("<=", &end));
        }
        (Some(start), Some(end)) => {
            // A reversed window matches either side, as the PHP query does.
            query = query.filter(time_cond(">=", &start) | time_cond("<=", &end));
        }
        (Some(start), None) => {
            query = query.filter(time_cond(">=", &start));
        }
        (None, Some(end)) => {
            query = query.filter(time_cond("<=", &end));
        }
        (None, None) => {}
    }

    query
}

/// Parse a date filter: a value with a time keeps it, otherwise the start or
/// the end of the day is used, as Carbon does.
fn parse_date_bound(value: &str, is_end: bool) -> Option<laravel::time::Timestamp> {
    let has_time = value.contains(':');

    if has_time {
        return parse_datetime(value);
    }

    let date = parse_date(value)?;
    let time = if is_end { "23:59:59" } else { "00:00:00" };

    parse_datetime(&format!("{date} {time}"))
}

fn parse_date(value: &str) -> Option<String> {
    for format in ["%Y-%m-%d", "%d-%m-%Y", "%Y/%m/%d", "%d/%m/%Y"] {
        if let Ok(date) = jiff::civil::Date::strptime(format, value.trim()) {
            return Some(date.to_string());
        }
    }

    None
}

fn parse_datetime(value: &str) -> Option<laravel::time::Timestamp> {
    let value = value.trim();

    // `YYYY-MM-DD HH:MM[:SS]`, in the application timezone (UTC by default).
    let candidate = value.replace(' ', "T");
    for format in ["%Y-%m-%dT%H:%M:%S", "%Y-%m-%dT%H:%M", "%Y-%m-%dT%H:%M:%S%.f"] {
        if let Ok(date_time) = jiff::civil::DateTime::strptime(format, &candidate) {
            // The application timezone is UTC (the PHP app runs with TZ=UTC).
            let zoned = date_time.to_zoned_datetime(jiff::tz::TimeZone::UTC).ok()?;

            return Some(zoned.timestamp());
        }
    }

    value.parse::<jiff::Timestamp>().ok()
}
