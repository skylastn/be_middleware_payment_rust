//! Response shapes, grouped by feature (`app/Model/Response`).
//!
//! One file per PHP resource class, named after it in snake case:
//! `PaymentMethodResource` lives in `payment/payment_method_response.rs`.

pub mod access;
pub mod auth;
pub mod dashboard;
pub mod discovery;
pub mod gateway;
pub mod history;
pub mod order;
pub mod payment;
pub mod project;
pub mod queue;
pub mod socket;
pub mod user;
