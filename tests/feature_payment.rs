//! Payment & payout feature tests grouped under `tests/feature/payment/`.

#[path = "common/mod.rs"]
mod common;

#[path = "feature/payment/bank_agi.rs"]
mod bank_agi;
#[path = "feature/payment/check_status.rs"]
mod check_status;
#[path = "feature/payment/client_payment.rs"]
mod client_payment;
#[path = "feature/payment/discovery.rs"]
mod discovery;
#[path = "feature/payment/payout_and_snap.rs"]
mod payout_and_snap;
#[path = "feature/payment/payout_create.rs"]
mod payout_create;
#[path = "feature/payment/stripe_confirm.rs"]
mod stripe_confirm;
