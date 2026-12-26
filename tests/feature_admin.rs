//! Admin feature tests grouped under `tests/feature/admin/`.

#[path = "common/mod.rs"]
mod common;

#[path = "feature/admin/access.rs"]
mod access;
#[path = "feature/admin/auth.rs"]
mod auth;
#[path = "feature/admin/branding.rs"]
mod branding;
#[path = "feature/admin/google_auth.rs"]
mod google_auth;
#[path = "feature/admin/log_viewer.rs"]
mod log_viewer;
#[path = "feature/admin/payment_config.rs"]
mod payment_config;
#[path = "feature/admin/payment_resources.rs"]
mod payment_resources;
#[path = "feature/admin/project.rs"]
mod project;
#[path = "feature/admin/queue.rs"]
mod queue;
