//! Malformed payloads are answered, never a panic or a 500.
//!
//! Every webhook parses attacker-controlled JSON, so a broken body must end in
//! a 4xx (or the gateway's own error code), exactly like PHP's exception
//! handling. The bodies below cover what a gateway or an attacker can send:
//! invalid JSON, an empty body, the wrong types, and a valid object that lacks
//! the fields the handler needs.

use laravel::testing::prelude::*;

const WEBHOOKS: &[&str] = &[
    "/api/callback/duitku",
    "/api/callback/midtrans",
    "/api/callback/xendit",
    "/api/callback/spnpay",
    "/api/callback/stripe",
    "/api/callback/payout/stripe",
    "/api/callback/paprika",
    "/api/bank/agi/notify-va",
    "/api/bank/agi/notify-qris",
    "/api/bank/agi/access-token",
    "/api/paprika/webhook",
    "/api/paprika/callback",
    "/api/paprika/snap/v1.0/access-token/b2b",
];

const BROKEN_BODIES: &[&str] = &[
    "",                              // empty
    "not json at all",               // invalid JSON
    "{\"broken\": ",                 // truncated JSON
    "[]",                            // an array, not an object
    "null",                          // JSON null
    "{\"amount\": \"not a number\"}", // a wrong type
    "{}",                            // valid, but missing everything
];

#[laravel::test]
async fn broken_webhook_bodies_never_panic(_app: Application) {
    for uri in WEBHOOKS {
        for body in BROKEN_BODIES {
            let response = _app
                .post(*uri)
                .header("Content-Type", "application/json")
                .body(*body)
                .await;

            let status = response.status().as_u16();
            // 501 is deliberate for unsupported gateway features (AGI virtual
            // accounts, as in PHP); anything else in the 5xx range hides a
            // panic or an unhandled error.
            assert!(
                status < 500 || status == 501,
                "{uri} with body {body:?} answered {status}, which hides a panic or an unhandled error"
            );
        }
    }
}

#[laravel::test]
async fn broken_merchant_bodies_never_panic(_app: Application) {
    // The merchant endpoints need a project token, which is absent here: the
    // point is that the body is never parsed before the token check.
    for uri in ["/api/order/create", "/api/order/stripe/confirm", "/api/payment/createPayment"] {
        for body in BROKEN_BODIES {
            let response = _app
                .post(uri)
                .header("Content-Type", "application/json")
                .body(*body)
                .await;

            let status = response.status().as_u16();
            assert!(status < 500, "{uri} with body {body:?} answered {status}");
        }
    }
}

#[laravel::test]
async fn broken_admin_bodies_never_panic(_app: Application) {
    for uri in [
        "/api/login/request-otp",
        "/api/login/verify-otp",
        "/api/callback/test",
    ] {
        for body in BROKEN_BODIES {
            let response = _app
                .post(uri)
                .header("Content-Type", "application/json")
                .body(*body)
                .await;

            let status = response.status().as_u16();
            assert!(status < 500, "{uri} with body {body:?} answered {status}");
        }
    }
}
