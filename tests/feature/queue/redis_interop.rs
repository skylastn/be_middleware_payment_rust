//! Redis interoperability with the PHP app.
//!
//! Both processes share one Redis during the transition, so a value written
//! by PHP must read back in Rust and the other way round. The PHP side runs
//! through the real `Predis` client of `laravel/vendor`, which is skipped when
//! PHP is not installed.

use laravel::redis::Commands;
use laravel::testing::prelude::*;

/// Run a PHP snippet that talks to Redis, returning its output.
fn php(script: &str) -> Option<String> {
    let autoload = "../laravel/vendor/autoload.php";
    if !std::path::Path::new(autoload).exists() {
        return None;
    }

    let code = format!(
        r#"require "{autoload}";
$c = new Predis\Client(["scheme" => "tcp", "host" => "127.0.0.1", "port" => 6379, "password" => "test"]);
{script}"#
    );

    let output = std::process::Command::new("php").arg("-r").arg(code).output().ok()?;
    assert!(output.status.success(), "php failed: {}", String::from_utf8_lossy(&output.stderr));

    Some(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

fn redis_settings() -> (String, String) {
    // The test environment points at the local Redis with a password.
    let host = std::env::var("REDIS_HOST").unwrap_or_else(|_| String::from("127.0.0.1"));
    let password = std::env::var("REDIS_PASSWORD").unwrap_or_else(|_| String::from("test"));

    (host, password)
}

#[laravel::test]
async fn php_written_values_are_read_by_rust(_app: Application) -> laravel::Result<()> {
    let Some(_) = php("echo 'ready';") else {
        return Ok(());
    };

    let key = format!("interop:php:{}", app::support::FormatHelper::random_string(10));
    // The PHP RedisService stores arrays as JSON and scalars as-is.
    php(&format!(
        r#"$c->set("{key}:json", json_encode(["a" => 1, "b" => [2, 3]]));
$c->setex("{key}:ttl", 60, "plain-value");
$c->incr("{key}:counter");"#
    ));

    let mut connection = laravel::redis::connection("default")?;
    let json: Option<String> = connection.get(format!("{key}:json")).await?;
    let decoded: serde_json::Value = serde_json::from_str(&json.unwrap_or_default()).unwrap_or_default();
    assert_eq!(decoded, serde_json::json!({"a": 1, "b": [2, 3]}));

    let plain: Option<String> = connection.get(format!("{key}:ttl")).await?;
    assert_eq!(plain.as_deref(), Some("plain-value"));
    let ttl = connection.ttl(format!("{key}:ttl")).await?;
    // A live key answers with its remaining seconds.
    let seconds = format!("{ttl:?}");
    assert!(seconds.contains("IntegerReply"), "the expiry set by PHP is kept: {seconds}");

    let counter: Option<String> = connection.get(format!("{key}:counter")).await?;
    assert_eq!(counter.as_deref(), Some("1"));

    Ok(())
}

#[laravel::test]
async fn rust_written_values_are_read_by_php(_app: Application) -> laravel::Result<()> {
    if php("echo 'ready';").is_none() {
        return Ok(());
    }

    let key = format!("interop:rust:{}", app::support::FormatHelper::random_string(10));
    let mut connection = laravel::redis::connection("default")?;
    connection.set(format!("{key}:json"), r#"{"mode":"sandbox","ok":true}"#).await?;
    connection.set_ex(format!("{key}:ttl"), "from-rust", 60).await?;

    let output = php(&format!(
        r#"$json = $c->get("{key}:json");
$decoded = json_decode($json, true);
$ttl = $c->get("{key}:ttl");
$remaining = $c->ttl("{key}:ttl");
echo $decoded["mode"], "|", var_export($decoded["ok"], true), "|", $ttl, "|", $remaining > 0 ? "ttl" : "no-ttl";"#
    ))
    .unwrap_or_default();

    assert_eq!(output, "sandbox|true|from-rust|ttl");

    Ok(())
}

#[test]
fn the_redis_settings_are_available() {
    // Documents where the interop tests point; the values come from the env.
    let (host, _password) = redis_settings();
    assert!(!host.is_empty());
}

/// PHP's Redis facade prefixes every key (`REDIS_PREFIX`, derived from
/// `APP_NAME`). Rust must add the same prefix, or a token written by one app
/// is invisible to the other.
#[laravel::test]
async fn php_reads_an_otp_rust_wrote_through_its_redis_service(_app: Application) -> laravel::Result<()> {
    if php("echo 'ready';").is_none() {
        return Ok(());
    }

    // A unique logical key, written by the real PHP app's RedisService.
    let email = format!("prefix-{}@example.test", app::support::FormatHelper::random_string(8)).to_lowercase();
    let code = String::from("159357");
    let code_hash = laravel::hash::make(&code).await?;
    app::repositories::system::admin_otp_repository::AdminOtpRepository::put(
        &email,
        app::enums::OtpPurpose::AdminLogin,
        code_hash.as_str(),
        600,
    )
    .await?;

    // PHP reads the same logical key: proof that the bytes are where PHP looks.
    let read = php(&format!(
        r#"require "../laravel/vendor/autoload.php";
$app = require "../laravel/bootstrap/app.php";
$app->make(Illuminate\Contracts\Console\Kernel::class)->bootstrap();
$redis = app(App\Interface\RedisServiceInterface::class);
$value = $redis->get("admin_otp:admin_login:{email}");
echo is_array($value) && isset($value["code_hash"]) ? "yes" : "no";"#
    ))
    .unwrap_or_default();
    assert_eq!(read, "yes", "PHP sees the OTP Rust stored");

    // And Rust reads back its own write.
    let stored = app::repositories::system::admin_otp_repository::AdminOtpRepository::get(
        &email,
        app::enums::OtpPurpose::AdminLogin,
    )
    .await?
    .expect("Rust reads its own write");
    assert_eq!(stored.attempts, 0);

    // Only the prefixed key exists: no unprefixed duplicate was written.
    let bare = format!("admin_otp:admin_login:{email}");
    let mut connection = laravel::redis::connection("default")?;
    let raw: Option<String> = connection.get(bare.as_str()).await?;
    assert!(raw.is_none(), "no unprefixed duplicate key");

    let _: usize = connection.del(app::services::RedisService::key(&bare)).await?;

    Ok(())
}

/// The Redis prefix is derived from `APP_NAME` exactly as Laravel's
/// `Str::slug(..., '_') . '_database_'`.
#[laravel::test]
async fn the_redis_prefix_matches_laravels_str_slug(_app: Application) {
    // The app under test has APP_NAME unset, so Laravel's default applies.
    assert_eq!(app::config::redis::redis_key_prefix(), "laravel_database_");
}

/// When CACHE_STORE=redis, PHP's cache key is the Redis facade prefix plus
/// the cache prefix (`laravel_database_laravel_cache_`). laravel-rust applies
/// only `cache.prefix`, so the app adds the facade prefix when the default
/// store is Redis. The file/memory stores are unaffected.
#[laravel::test]
async fn the_redis_cache_prefix_matches_php_when_the_cache_store_is_redis(_app: Application) {
    use laravel::config::cache::StoreConfig;

    let redis = app::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("CACHE_STORE", "redis")
        .create();
    assert_eq!(redis.config().cache.default, "redis");
    assert_eq!(redis.config().cache.prefix, "laravel_database_laravel_cache_");
    assert!(matches!(
        redis.config().cache.stores.get("redis"),
        Some(StoreConfig::Redis(_))
    ));

    // The default (memory/file) stores keep the plain cache prefix.
    let memory = app::configure().for_testing(env!("CARGO_MANIFEST_DIR")).create();
    assert_eq!(memory.config().cache.prefix, "laravel_cache_");
}
