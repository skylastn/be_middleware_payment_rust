use app::support::FormatHelper;

#[test]
fn formats_utc_timestamps_in_app_timezone() {
    let created: jiff::Timestamp = "2026-12-26T16:23:07Z".parse().unwrap();
    let expired: jiff::Timestamp = "2026-12-26T17:23:07Z".parse().unwrap();

    let jakarta = FormatHelper::parse_timezone("Asia/Jakarta");
    assert_eq!(
        FormatHelper::format_timestamp_in_tz(created, &jakarta),
        "2026-12-26T23:23:07+07:00"
    );
    assert_eq!(
        FormatHelper::format_timestamp_in_tz(expired, &jakarta),
        "2026-12-27T00:23:07+07:00"
    );

    let utc = FormatHelper::parse_timezone("Invalid/Zone");
    assert_eq!(
        FormatHelper::format_timestamp_in_tz(created, &utc),
        "2026-12-26T16:23:07+00:00"
    );
}
