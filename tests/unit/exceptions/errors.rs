use app::exceptions::{AuthError, GatewayError, PayoutError};

#[test]
fn auth_error_maps_variants_to_expected_http_statuses() {
    let validation = AuthError::Validation(String::from("Invalid OTP"));
    assert_eq!(validation.status(), 422);
    assert_eq!(validation.to_string(), "Invalid OTP");

    let unauthorized = AuthError::Unauthorized(String::from("Account disabled"));
    assert_eq!(unauthorized.status(), 401);
    assert_eq!(unauthorized.to_string(), "Account disabled");
}

#[test]
fn gateway_and_payout_errors_preserve_message_and_codes() {
    let gateway_default = GatewayError::new("Declined");
    assert_eq!(gateway_default.code, 400);
    assert_eq!(gateway_default.to_string(), "Declined");

    let gateway_custom = GatewayError::with_code("Timeout", 504);
    assert_eq!(gateway_custom.code, 504);
    assert_eq!(gateway_custom.message, "Timeout");

    let payout_default = PayoutError::new("Insufficient balance");
    assert_eq!(payout_default.code, 400);
    assert_eq!(payout_default.to_string(), "Insufficient balance");

    let payout_custom = PayoutError::with_code("Upstream error", 502);
    assert_eq!(payout_custom.code, 502);
    assert_eq!(payout_custom.message, "Upstream error");
}

#[test]
fn converts_laravel_error_into_domain_errors_with_400_code() {
    let gateway = GatewayError::from(laravel::Error::msg("boom"));
    assert_eq!(gateway.code, 400);
    assert!(gateway.message.contains("boom"));

    let payout = PayoutError::from(laravel::Error::msg("oops"));
    assert_eq!(payout.code, 400);
    assert!(payout.message.contains("oops"));
}
