//! The application's data shapes, as the PHP `app/Model` tree:
//! [`entity`] holds the database models, and the request and response types
//! live next to the handlers that use them.

pub mod entity;
pub mod request;
pub mod response;

pub use entity::*;
