//! Live sandbox checks, opt-in only.
//!
//! These tests talk to real gateway sandboxes, so they run only when the
//! credentials are provided (`LIVE_SANDBOX=1` and the gateway's key in the
//! environment). The regular suite never reaches the network.

use laravel::testing::prelude::*;

fn live() -> bool {
    std::env::var("LIVE_SANDBOX").is_ok_and(|value| value == "1")
}

#[laravel::test]
async fn stripe_sandbox_reaches_the_api(_app: Application) {
    let Ok(secret) = std::env::var("STRIPE_TEST_SECRET") else {
        return;
    };
    if !live() {
        return;
    }

    // A read-only call: list one PaymentIntent.
    let response = laravel::http::client::get("https://api.stripe.com/v1/payment_intents?limit=1")
        .header("Authorization", format!("Bearer {secret}"))
        .send()
        .await
        .expect("Stripe answers");

    assert_eq!(response.status().as_u16(), 200, "the sandbox key is accepted");
}

#[laravel::test]
async fn xendit_sandbox_reaches_the_api(_app: Application) {
    let Ok(secret) = std::env::var("XENDIT_TEST_SECRET") else {
        return;
    };
    if !live() {
        return;
    }

    use base64::Engine as _;
    let authorization = format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(format!("{secret}:"))
    );

    let response = laravel::http::client::get("https://api.xendit.co/v2/invoices?limit=1")
        .header("Authorization", authorization)
        .send()
        .await
        .expect("Xendit answers");

    assert_eq!(response.status().as_u16(), 200, "the sandbox key is accepted");
}
