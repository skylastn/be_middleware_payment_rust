//! Payment Middleware & Aggregator Backend, in Rust on Laravel for Rust.
//!
//! The modules mirror the PHP application this replaces:
//! `enums`, `models`, `repositories`, `services`, `http`, and `support`.

pub mod auth;
pub mod config;
pub mod enums;
pub mod exceptions;
pub mod http;
pub mod mail;
pub mod queue;
pub mod routes;
pub mod support;

mod app;
pub mod console;
pub mod jobs;
pub mod models;
pub mod repositories;
pub mod services;
pub mod testing;

pub use app::{configure, create};
