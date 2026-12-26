use app::config::logging::{daily_log_filename, prune_old_daily_logs};
use app::support::FormatHelper;

#[test]
fn daily_log_filename_follows_app_timezone() {
    let ts: jiff::Timestamp = "2026-12-26T17:13:38Z".parse().unwrap();

    let jakarta = FormatHelper::parse_timezone("Asia/Jakarta");
    assert_eq!(daily_log_filename(ts, &jakarta), "laravel.2026-12-27.log");

    let utc = FormatHelper::parse_timezone("UTC");
    assert_eq!(daily_log_filename(ts, &utc), "laravel.2026-12-26.log");
}

#[test]
fn prune_old_daily_logs_keeps_newest_and_ignores_other_files() {
    let dir = std::env::temp_dir().join(format!(
        "mp-daily-log-test-{}",
        FormatHelper::random_string(10)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    struct RemoveDirOnDrop(std::path::PathBuf);
    impl Drop for RemoveDirOnDrop {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = RemoveDirOnDrop(dir.clone());

    for name in [
        "laravel.2026-12-23.log",
        "laravel.2026-12-24.log",
        "laravel.2026-12-25.log",
        "laravel.2026-12-26.log",
        "custom.log",
    ] {
        std::fs::write(dir.join(name), "x").unwrap();
    }

    prune_old_daily_logs(&dir, 2);

    assert!(!dir.join("laravel.2026-12-23.log").exists());
    assert!(!dir.join("laravel.2026-12-24.log").exists());
    assert!(dir.join("laravel.2026-12-25.log").exists());
    assert!(dir.join("laravel.2026-12-26.log").exists());
    assert!(dir.join("custom.log").exists());
}
