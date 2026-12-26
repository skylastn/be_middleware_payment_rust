use app::config::database::sanitize_timezone;

#[test]
fn accepts_valid_timezones_and_rejects_injection() {
    assert_eq!(sanitize_timezone("+07:00"), "+07:00");
    assert_eq!(sanitize_timezone(" +00:00 "), "+00:00");
    assert_eq!(sanitize_timezone("Asia/Jakarta"), "Asia/Jakarta");
    assert_eq!(sanitize_timezone("UTC"), "UTC");
    assert_eq!(sanitize_timezone("UTC'; DROP TABLE orders; --"), "");
    assert_eq!(sanitize_timezone(""), "");
}
