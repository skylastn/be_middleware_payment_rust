//! Every application route the PHP app registers is answered by the Rust router.

use laravel::testing::prelude::*;

/// Routes reachable without a token: they answer with anything but 404/405.
const PUBLIC_ROUTES: &[(&str, &str)] = &[
    ("GET", "/api/version"),
    ("GET", "/api/payment/getPaymentCategory"),
    ("GET", "/api/payment/getPaymentMethod"),
    ("GET", "/api/payment/getDetailPaymentMethod"),
    ("GET", "/api/payment/category/1"),
    ("GET", "/api/payment/method/1"),
    ("POST", "/api/login/request-otp"),
    ("POST", "/api/login/verify-otp"),
];

#[laravel::test]
async fn public_php_routes_exist(_app: Application) {
    for (method, uri) in PUBLIC_ROUTES {
        let method = laravel::http::Method::from_bytes(method.as_bytes()).expect("a method");
        let response = _app.request(method, *uri).await;
        let status = response.status().as_u16();
        assert!(status != 404 && status != 405, "{uri} is routed (got {status})");
    }
}

#[laravel::test]
async fn token_protected_php_routes_exist(_app: Application) {
    // Without a token these answer 401 (or 400 with code 401), never 404/405.
    for uri in [
        "/api/order",
        "/api/order/summary",
        "/api/order/detail",
        "/api/order/checkOrderStatus",
        "/api/order/create",
        "/api/order/set-success",
        "/api/order/stripe/confirm",
        "/api/payment/createPayment",
        "/api/payout/create",
        "/api/payment-repositories/1",
        "/api/client/order/detail",
        "/api/client/order/checkOrderStatus",
        "/api/client/order/createPayment",
        "/api/client/payment/getPaymentCategory",
        "/api/client/payment/getPaymentMethod",
        "/api/client/payment/getDetailPaymentMethod",
        "/api/uat/orders",
        "/api/uat/gateways/bank_agi/repositories",
        "/api/uat/bank-agi/generate-qr",
        "/api/uat/bank-agi/notify",
        "/api/uat/bank-agi/query-status",
        "/api/uat/bank-agi/probe",
        "/api/other/duitkuEncrpyt",
        "/api/other/duitkuPaymentSync",
        "/api/test/queue",
        "/api/admin/me",
        "/api/admin/logout",
        "/api/admin/dashboard",
        "/api/admin/gateway-history",
        "/api/admin/orders",
        "/api/admin/orders/summary",
        "/api/admin/orders/1",
        "/api/admin/orders/1/resend-callback",
        "/api/admin/orders/1/set-success",
    ] {
        // A GET also matches a POST-only route as 405: both prove it exists.
        let response = _app.get(uri).await;
        let status = response.status().as_u16();
        assert!(status != 404, "{uri} is routed (got {status})");
    }
}

#[laravel::test]
async fn webhook_php_routes_exist(_app: Application) {
    for uri in [
        "/api/callback/duitku",
        "/api/callback/midtrans",
        "/api/callback/xendit",
        "/api/callback/spnpay",
        "/api/callback/stripe",
        "/api/callback/payout/stripe",
        "/api/callback/paprika",
        "/api/paprika/webhook",
        "/api/paprika/snap/v1.0/access-token/b2b",
        "/api/bank/agi/access-token",
        "/api/bank/agi/notify-va",
        "/api/bank/agi/notify-qris",
    ] {
        let response = _app.post(uri).json(serde_json::json!({})).await;
        let status = response.status().as_u16();
        // A gateway may answer 404 itself ("Transaction Not Found"): that is a
        // routed request. The router's own 404 is the plain framework error.
        let body = response.text();
        let router_404 = status == 404 && body.contains("laravel");
        assert!(!router_404 && status != 405, "{uri} is routed (got {status})");
    }
}
