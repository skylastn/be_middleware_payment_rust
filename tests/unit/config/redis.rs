use app::config::redis::{percent_encode_userinfo, redis, redis_cache_db, redis_default_db};
use laravel::config::Env;
use laravel::str::Str;

#[test]
fn the_prefix_has_laravels_shape() {
    // `Str::slug($name, '_')` as Laravel's `database.php` computes it.
    assert_eq!("My App".slug_with("_"), "my_app");
    assert_eq!("Payment Middleware 2".slug_with("_"), "payment_middleware_2");
    assert_eq!("A.B/C".slug_with("_"), "abc");
    assert_eq!("".slug_with("_"), "");
}

#[test]
fn redis_password_with_special_chars_is_percent_encoded() {
    let encoded = percent_encode_userinfo("@p@ss:w0rd!/#% 1");
    let built = format!("redis://:{encoded}@127.0.0.1:6379");
    let parsed = url::Url::parse(&built).expect("valid redis URL");

    assert_eq!(parsed.host_str(), Some("127.0.0.1"));
    assert_eq!(parsed.port(), Some(6379));
    assert_eq!(parsed.password(), Some("%40p%40ss%3Aw0rd%21%2F%23%25%201"));
}

#[test]
fn redis_cache_db_stays_independent_of_redis_db() {
    let env = Env::from_iter([("REDIS_HOST", "127.0.0.1"), ("REDIS_DB", "3")]);
    assert_eq!(redis_default_db(&env), 3);
    assert_eq!(redis_cache_db(&env), 1);

    let cfg = redis(&env);
    assert_eq!(cfg.connections.get("default").unwrap().database, Some(3));
    assert_eq!(cfg.connections.get("cache").unwrap().database, Some(1));

    let custom = Env::from_iter([
        ("REDIS_HOST", "127.0.0.1"),
        ("REDIS_DB", "3"),
        ("REDIS_CACHE_DB", "4"),
    ]);
    let cfg = redis(&custom);
    assert_eq!(cfg.connections.get("default").unwrap().database, Some(3));
    assert_eq!(cfg.connections.get("cache").unwrap().database, Some(4));
}
