//! Request types, grouped by feature (`app/Model/Request`).
//!
//! One file per PHP request class, named after it in snake case:
//! `CreatePaymentMethodRequest` lives in `payment/create_payment_method_request.rs`.

pub mod access;
pub mod auth;
pub mod dashboard;
pub mod payment;
pub mod project;
pub mod uat;
pub mod user;
