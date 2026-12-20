//! Order listing and summary parity with `OrderFilterApiTest.php`.
//!
//! The filters mirror the PHP query exactly, including its time-of-day
//! normalization and the reversed-window behaviour.

use app::enums::{OrderStatus, PaymentModeType};
use app::models::Order;
use app::models::request::payment::OrderFilters;
use app::services::payment::order_query_service::{self, OrderQueryService};
use laravel::model::create;
use laravel::testing::prelude::*;

async fn order(
    reference: &str,
    status: OrderStatus,
    amount: i64,
    email: &str,
    payment_method: &str,
) -> laravel::Result<Order> {
    create!(Order {
        id: format!("{}-{}", chrono::Utc::now().format("%Y%m%d"), app::support::FormatHelper::random_string(5)),
        payment_repository_id: None,
        r#type: String::from("ORD"),
        reference: reference.to_owned(),
        name: Some(String::from("Customer")),
        payment_method: Some(payment_method.to_owned()),
        amount: laravel::numeric::Decimal::from(amount),
        expired_at: None,
        value: None,
        address: None,
        phone: Some(String::from("0812")),
        status: Some(status),
        mode: PaymentModeType::Sandbox,
        email: Some(email.to_owned()),
        request: None,
        response: None,
        callback: None,
        url: None,
        return_url: None,
        notes: Some(String::from("note")),
        gateway_reference: None,
        gateway_bill_number: None,
    })
    .await
}

fn base_filters() -> OrderFilters {
    OrderFilters {
        per_page: 10,
        page: 1,
        ..OrderFilters::default()
    }
}

#[laravel::test]
async fn filters_by_status_mode_and_type(_app: Application) -> laravel::Result<()> {
    let suffix = app::support::FormatHelper::random_string(8);
    let success = order(&format!("ORD-S-{suffix}"), OrderStatus::Success, 1000, "a@example.test", "BCA").await?;
    let pending = order(&format!("ORD-P-{suffix}"), OrderStatus::Pending, 2000, "b@example.test", "BNI").await?;

    let mut filters = base_filters();
    filters.status = Some(String::from("SUCCESS"));
    let rows = OrderQueryService::filtered_orders(&filters).await?;
    assert!(rows.iter().any(|row| row.id == success.id));
    assert!(!rows.iter().any(|row| row.id == pending.id));

    // `all` means no filter.
    let mut filters = base_filters();
    filters.status = Some(String::from("all"));
    let rows = OrderQueryService::filtered_orders(&filters).await?;
    assert!(rows.iter().any(|row| row.id == success.id));
    assert!(rows.iter().any(|row| row.id == pending.id));

    // Mode filters on the enum column.
    let mut filters = base_filters();
    filters.mode = Some(String::from("sandbox"));
    let rows = OrderQueryService::filtered_orders(&filters).await?;
    assert!(rows.iter().any(|row| row.id == success.id));

    Ok(())
}

#[laravel::test]
async fn filters_by_email_case_insensitively(_app: Application) -> laravel::Result<()> {
    let suffix = app::support::FormatHelper::random_string(8);
    let target = order(
        &format!("ORD-E-{suffix}"),
        OrderStatus::Pending,
        500,
        &format!("Mixed{}@Example.test", suffix.to_uppercase()),
        "QRIS",
    )
    .await?;
    let other = order(&format!("ORD-O-{suffix}"), OrderStatus::Pending, 500, "other@example.test", "QRIS").await?;

    let mut filters = base_filters();
    filters.email = Some(format!("mixed{}@example.test", suffix.to_uppercase()));
    let rows = OrderQueryService::filtered_orders(&filters).await?;

    assert!(rows.iter().any(|row| row.id == target.id));
    assert!(!rows.iter().any(|row| row.id == other.id));

    Ok(())
}

#[laravel::test]
async fn search_matches_several_columns(_app: Application) -> laravel::Result<()> {
    let suffix = app::support::FormatHelper::random_string(8);
    let target = order(&format!("ORD-SEARCH-{suffix}"), OrderStatus::Pending, 700, "s@example.test", "MANDIRI").await?;

    let mut filters = base_filters();
    filters.search = Some(format!("SEARCH-{suffix}"));
    let rows = OrderQueryService::filtered_orders(&filters).await?;

    assert!(rows.iter().any(|row| row.id == target.id));

    Ok(())
}

#[laravel::test]
async fn repository_scope_limits_the_list(_app: Application) -> laravel::Result<()> {
    let suffix = app::support::FormatHelper::random_string(8);
    let visible_repo = uuid::Uuid::new_v4().to_string();
    let hidden_repo = uuid::Uuid::new_v4().to_string();

    let mut visible = order(&format!("ORD-V-{suffix}"), OrderStatus::Pending, 100, "v@example.test", "VA").await?;
    visible
        .update()
        .payment_repository_id(Some(visible_repo.clone()))
        .await?;

    let mut hidden = order(&format!("ORD-H-{suffix}"), OrderStatus::Pending, 100, "h@example.test", "VA").await?;
    hidden
        .update()
        .payment_repository_id(Some(hidden_repo.clone()))
        .await?;

    let mut filters = base_filters();
    filters.allowed_repository_ids = Some(vec![visible_repo]);
    let rows = OrderQueryService::filtered_orders(&filters).await?;

    assert!(rows.iter().any(|row| row.id == visible.id));
    assert!(!rows.iter().any(|row| row.id == hidden.id));

    Ok(())
}

#[laravel::test]
async fn pagination_reports_the_total(_app: Application) -> laravel::Result<()> {
    let suffix = app::support::FormatHelper::random_string(8);
    order(&format!("ORD-PG-1-{suffix}"), OrderStatus::Pending, 100, "p1@example.test", "VA").await?;
    order(&format!("ORD-PG-2-{suffix}"), OrderStatus::Pending, 100, "p2@example.test", "VA").await?;

    let mut filters = base_filters();
    filters.per_page = 1;
    filters.page = 1;
    // The suffix alone is run-unique, and it appears in both references
    // (`ORD-PG-1-{suffix}`), so the total counts only this test's rows.
    filters.search = Some(suffix.clone());
    let (total, rows) = OrderQueryService::paginated_orders(&filters).await?;

    assert!(total >= 2, "both seeded orders count");
    assert_eq!(rows.len(), 1);

    filters.page = 2;
    let (_, second) = OrderQueryService::paginated_orders(&filters).await?;
    assert_eq!(second.len(), 1);
    assert_ne!(rows[0].id, second[0].id);

    Ok(())
}

#[laravel::test]
async fn summary_aggregates_amounts_and_statuses(_app: Application) -> laravel::Result<()> {
    let suffix = app::support::FormatHelper::random_string(8);
    order(&format!("ORD-SM1-{suffix}"), OrderStatus::Success, 1500, "s1@example.test", "VA").await?;
    order(&format!("ORD-SM2-{suffix}"), OrderStatus::Success, 2500, "s2@example.test", "VA").await?;
    order(&format!("ORD-SM3-{suffix}"), OrderStatus::Failed, 1000, "s3@example.test", "VA").await?;

    // Search the run-unique suffix: rows from earlier runs share the prefix.
    let mut filters = base_filters();
    filters.search = Some(suffix.clone());
    let summary = OrderQueryService::summarize(&filters).await?;

    assert_eq!(summary.total_orders, 3);
    assert_eq!(summary.total_amount.to_f64(), Some(5000.0));
    let success = summary.status_breakdown.get("SUCCESS").expect("success bucket");
    assert_eq!(success.count, 2);
    assert_eq!(success.amount.to_f64(), Some(4000.0));
    let failed = summary.status_breakdown.get("FAILED").expect("failed bucket");
    assert_eq!(failed.count, 1);

    Ok(())
}

#[test]
fn time_normalization_matches_php() {
    assert_eq!(order_query_service::normalize_time("9", false), "09:00:00");
    assert_eq!(order_query_service::normalize_time("9", true), "09:59:59");
    assert_eq!(order_query_service::normalize_time("09:30", false), "09:30:00");
    assert_eq!(order_query_service::normalize_time("09:30", true), "09:30:59");
    assert_eq!(order_query_service::normalize_time("09:30:15", true), "09:30:15");
    assert_eq!(order_query_service::normalize_time("bad", true), "bad");
}

#[test]
fn hour_expands_into_the_window() {
    let filters = OrderFilters {
        hour: Some(String::from("8-10")),
        ..OrderFilters::default()
    };
    assert_eq!(
        filters.time_window(),
        (Some(String::from("08:00:00")), Some(String::from("10:59:59")))
    );

    let filters = OrderFilters {
        hour: Some(String::from("9")),
        ..OrderFilters::default()
    };
    assert_eq!(
        filters.time_window(),
        (Some(String::from("09:00:00")), Some(String::from("09:59:59")))
    );

    // Explicit bounds win over `hour`.
    let filters = OrderFilters {
        hour: Some(String::from("9")),
        start_time: Some(String::from("11:00")),
        end_time: Some(String::from("12:00")),
        ..OrderFilters::default()
    };
    assert_eq!(
        filters.time_window(),
        (Some(String::from("11:00:00")), Some(String::from("12:00:59")))
    );
}

#[test]
fn email_list_is_split_and_deduplicated() {
    assert_eq!(
        order_query_service::parse_email_list(" a@x.com, b@y.com ,a@x.com,"),
        vec!["a@x.com", "b@y.com"]
    );
    assert!(order_query_service::parse_email_list("  ,  ").is_empty());
}
