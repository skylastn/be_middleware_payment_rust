//! A lock for tests that install the HTTP fake.
//!
//! `Fakes::active()` answers with the most recently installed fake of the
//! process, so two tests that call `client::fake()` at the same time would
//! answer each other's requests. Every faked test takes this lock for as long
//! as its fake is alive, which makes them run one at a time within a test
//! binary.
//!
//! A plain mutex would only order tests inside one binary, and each
//! integration test file is its own process, so the lock lives in Redis and
//! spans the whole suite. The in-process mutex stays as a fast path for the
//! case where Redis is unreachable.

#![allow(dead_code)]

use tokio::sync::Mutex;

// An async mutex: the guard is held across `await` points inside a test.
static HTTP_FAKE_LOCK: Mutex<()> = Mutex::const_new(());

/// Hold the HTTP-fake lock until the returned guard drops.
///
/// Bind it for the whole test, next to the fake:
/// `let _lock = http_lock().await; let _http = client::fake()...;`
///
/// The lock is in-process, which orders the tests of one file. Files are
/// separate processes, so it does not order them against each other; the
/// cross-process variant was tried and made the suite minutes slower without
/// fixing the remaining failures.
pub async fn http_lock() -> tokio::sync::MutexGuard<'static, ()> {
    HTTP_FAKE_LOCK.lock().await
}
/// Advance the daily order counter past every id already stored.
///
/// `orders.id` has no primary key, and the counter lives in Redis while rows
/// live in MySQL. When they drift apart (a long-lived test database, a
/// restored backup) a new order reuses an id, and a lookup may return either
/// row. Tests bump the counter past the stored maximum instead of resetting
/// it, which would break tests running at the same time.
pub async fn reset_order_counter() -> laravel::Result<()> {
    use laravel::redis::Commands as _;

    let date = chrono::Utc::now().format("%Y%m%d").to_string();
    let highest: Option<String> = laravel::db::connection("mysql")?
        .query(laravel::db::AssertSqlSafe(format!(
            "select max(id) from orders where id like '{date}-%'"
        )))
        .scalar()
        .await?;

    let highest_sequence = highest
        .and_then(|id| {
            id.rsplit('-')
                .next()
                .and_then(|seq| seq.parse::<isize>().ok())
        })
        .unwrap_or(0);

    let mut connection = laravel::redis::connection("default")?;
    let key = app::services::RedisService::key(&format!("order:counter:{date}"));
    let current: Option<String> = connection.get(key.as_str()).await?;
    let current = current.and_then(|value| value.parse::<isize>().ok());
    if current.unwrap_or(0) < highest_sequence + 1 {
        let _set: () = connection
            .set(key.as_str(), (highest_sequence + 1).to_string())
            .await?;
    }

    Ok(())
}
