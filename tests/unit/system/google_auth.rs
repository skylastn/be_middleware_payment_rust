use app::services::system::google_auth_service::{
    build_authorize_url, login_error_redirect, pkce_code_challenge, validate_google_claims,
};
use serde_json::json;

#[test]
fn pkce_challenge_matches_rfc7636_vector() {
    // RFC 7636 Appendix B test vector.
    let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
    assert_eq!(
        pkce_code_challenge(verifier),
        "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
    );
}

#[test]
fn authorize_url_includes_pkce_state_and_single_domain_hint() {
    let url = build_authorize_url(
        "client-123.apps.googleusercontent.com",
        "https://payment.example.com/api/auth/google/callback",
        "state-xyz",
        "challenge-abc",
        &["example.com".to_owned()],
    );
    assert!(url.starts_with("https://accounts.google.com/o/oauth2/v2/auth?"));
    assert!(url.contains("client_id=client-123.apps.googleusercontent.com"));
    assert!(url.contains("code_challenge=challenge-abc"));
    assert!(url.contains("code_challenge_method=S256"));
    assert!(url.contains("state=state-xyz"));
    assert!(url.contains("hd=example.com"));
}

#[test]
fn validate_google_claims_enforces_audience_issuer_expiry_verified_and_domain() {
    let now = 1_700_000_000;
    let client_id = "client-123.apps.googleusercontent.com";
    let valid = json!({
        "aud": client_id,
        "iss": "https://accounts.google.com",
        "exp": (now + 300).to_string(),
        "email_verified": "true",
        "email": "Admin@Example.com"
    });

    assert_eq!(
        validate_google_claims(&valid, client_id, &[], now).unwrap(),
        "admin@example.com"
    );
    assert_eq!(
        validate_google_claims(&valid, client_id, &["example.com".to_owned()], now).unwrap(),
        "admin@example.com"
    );
    assert!(validate_google_claims(&valid, client_id, &["other.com".to_owned()], now).is_err());

    let wrong_aud = json!({ "aud": "other", "iss": "https://accounts.google.com", "exp": now + 300, "email_verified": true, "email": "a@example.com" });
    assert!(validate_google_claims(&wrong_aud, client_id, &[], now).is_err());

    let wrong_iss = json!({ "aud": client_id, "iss": "https://evil.test", "exp": now + 300, "email_verified": true, "email": "a@example.com" });
    assert!(validate_google_claims(&wrong_iss, client_id, &[], now).is_err());

    let expired = json!({ "aud": client_id, "iss": "https://accounts.google.com", "exp": now - 1, "email_verified": true, "email": "a@example.com" });
    assert!(validate_google_claims(&expired, client_id, &[], now).is_err());

    let unverified = json!({ "aud": client_id, "iss": "https://accounts.google.com", "exp": now + 300, "email_verified": false, "email": "a@example.com" });
    assert!(validate_google_claims(&unverified, client_id, &[], now).is_err());
}

#[test]
fn error_redirect_url_encodes_message() {
    let url = login_error_redirect("Access denied & retry");
    assert_eq!(url, "/login?google_error=Access+denied+%26+retry");
}
