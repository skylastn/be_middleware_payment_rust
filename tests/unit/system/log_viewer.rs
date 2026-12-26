use app::http::handlers::log_viewer::{
    format_log_datetime, format_size, is_safe_log_identifier, parse_log_entries,
};
use app::support::FormatHelper;

#[test]
fn validates_log_identifiers_against_traversal() {
    assert!(is_safe_log_identifier("laravel.2026-12-26.log"));
    assert!(is_safe_log_identifier("laravel-2026-12-26.log"));

    for bad in [
        "",
        "../secret.log",
        "subdir/laravel.log",
        "a\\b.log",
        "laravel.txt",
        "laravel.log\0.txt",
        "..log",
    ] {
        assert!(!is_safe_log_identifier(bad), "should reject {bad:?}");
    }
}

#[test]
fn formats_sizes_human_readably() {
    assert_eq!(format_size(512), "512 B");
    assert_eq!(format_size(2048), "2.00 KB");
    assert_eq!(format_size(5 * 1024 * 1024), "5.00 MB");
}

#[test]
fn parses_json_monolog_tracing_and_multiline_entries() {
    let sample = "\
{\"time\":\"2026-12-26T15:57:23.123456Z\",\"level\":\"error\",\"message\":\"boom\",\"fields\":{\"order_id\":7}}
[2026-12-26 22:55:36] production.WARNING: slow query
\x1b[32m2026-12-26T16:00:01.000000Z\x1b[0m  INFO app::orders: order created
  detail line 1
";

    let entries = parse_log_entries(sample, "laravel.2026-12-26.log", 200, "200 B");
    assert_eq!(entries.len(), 3);

    assert_eq!(entries[0].level, "ERROR");
    assert_eq!(entries[0].level_class, "danger");
    assert_eq!(entries[0].message, "boom");
    assert_eq!(entries[0].time, "15:57:23");
    assert!(entries[0].context.is_some());

    assert_eq!(entries[1].level, "WARNING");
    assert_eq!(entries[1].level_class, "warning");
    assert_eq!(entries[1].extra.environment.as_deref(), Some("production"));
    assert_eq!(entries[1].message, "slow query");

    assert_eq!(entries[2].level, "INFO");
    assert_eq!(entries[2].message, "app::orders: order created");
    assert!(entries[2].full_text.contains("detail line 1"));
    assert!(!entries[2].full_text.contains("\x1b["));
}

#[test]
fn parses_laravel_rust_with_context_error_lines() {
    let sample = concat!(
        "2026-12-26T16:05:12.123456Z ERROR ",
        "request{id=\"req-1\" method=\"POST\" path=\"/api/order/create\"}: ",
        "app::support::log_helper: ip=\"127.0.0.1\" key=\"error_create_order\" ",
        "error={\"ip\":\"127.0.0.1\",\"message\":\"Payment repository not found\"}\n",
        "2026-12-26T16:05:13.000000Z ERROR ",
        "app::http::controllers::admin::helpers: Admin API request failed code=400 message=\"boom\"\n",
    );

    let entries = parse_log_entries(sample, "laravel.2026-12-26.log", 500, "500 B");
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].level, "ERROR");
    assert_eq!(entries[0].level_class, "danger");
    assert!(entries[0].message.contains("error_create_order"));
    assert_eq!(entries[1].level, "ERROR");
    assert!(entries[1].message.contains("Admin API request failed"));
}

#[test]
fn converts_utc_log_timestamps_to_target_timezone() {
    let jakarta = FormatHelper::parse_timezone("Asia/Jakarta");
    let (dt, time) = format_log_datetime("2026-12-26T17:00:46.650000Z", &jakarta);
    assert_eq!(dt, "2026-12-27T00:00:46+07:00");
    assert_eq!(time, "00:00:46");

    let (monolog_dt, monolog_time) = format_log_datetime("2026-12-26 23:55:36", &jakarta);
    assert_eq!(monolog_dt, "2026-12-26 23:55:36");
    assert_eq!(monolog_time, "23:55:36");
}
