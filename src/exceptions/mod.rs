//! Errors raised by the services, as the PHP `app/Exceptions` tree.
//!
//! One file per error type: `GatewayError` lives in `gateway_error.rs`.

pub mod auth_error;
pub mod gateway_error;
pub mod payout_error;

pub use auth_error::AuthError;
pub use gateway_error::GatewayError;
pub use payout_error::PayoutError;
