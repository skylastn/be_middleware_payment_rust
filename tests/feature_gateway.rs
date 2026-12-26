//! Gateway adapter feature tests grouped under `tests/feature/gateway/`.

#[path = "common/mod.rs"]
mod common;

#[path = "feature/gateway/adapters.rs"]
mod adapters;
#[path = "feature/gateway/bank_agi.rs"]
mod bank_agi;
#[path = "feature/gateway/bank_agi_cases.rs"]
mod bank_agi_cases;
#[path = "feature/gateway/history.rs"]
mod history;
#[path = "feature/gateway/paprika.rs"]
mod paprika;
#[path = "feature/gateway/spnpay_stripe.rs"]
mod spnpay_stripe;
