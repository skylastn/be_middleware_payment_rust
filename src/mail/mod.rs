//! Custom mail transports registered with `laravel-rust`.

pub mod smtp_transport;

pub use smtp_transport::{SmtpTransport, register};
