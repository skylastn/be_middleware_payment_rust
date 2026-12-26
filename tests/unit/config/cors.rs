use app::config::cors::{allowed_origins, cors};
use laravel::config::Env;
use laravel::config::cors::Allowed;

#[test]
fn falls_back_to_app_url_when_cors_origins_unset_or_blank() {
    let env = Env::from_iter([("CORS_ALLOWED_ORIGINS", "   ")]);

    let allowed = allowed_origins(&env, "https://payment.example.com");
    match allowed {
        Allowed::Only(values) => {
            assert_eq!(values.len(), 1);
            assert_eq!(values[0].to_str().unwrap(), "https://payment.example.com");
        }
        Allowed::Any => panic!("expected explicit origin list"),
    }
}

#[test]
fn wildcard_allows_any_origin_and_empty_restricts_all() {
    let wildcard = Env::from_iter([("CORS_ALLOWED_ORIGINS", "https://a.example, *")]);
    assert!(matches!(
        allowed_origins(&wildcard, "https://fallback.example"),
        Allowed::Any
    ));

    let empty = Env::default();
    match allowed_origins(&empty, "") {
        Allowed::Only(values) => assert!(values.is_empty()),
        Allowed::Any => panic!("empty origins must not allow wildcard"),
    }
}

#[test]
fn trims_entries_skips_invalid_headers_and_sets_expected_paths() {
    let env = Env::from_iter([(
        "CORS_ALLOWED_ORIGINS",
        " https://one.example , , invalid\norigin , https://two.example ",
    )]);

    let config = cors(&env, "https://fallback.example");
    assert_eq!(config.paths, vec!["api/*", "build/*", "storage/*"]);
    assert!(!config.credentials);
    match config.origins {
        Allowed::Only(values) => {
            let rendered: Vec<&str> = values.iter().map(|v| v.to_str().unwrap()).collect();
            assert_eq!(rendered, vec!["https://one.example", "https://two.example"]);
        }
        Allowed::Any => panic!("expected explicit origin list"),
    }
}
