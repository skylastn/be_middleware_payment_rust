//! Data access (`app/Repository` in the PHP app).
//!
//! Controllers and services ask a repository for data; the queries live here,
//! grouped by feature like the services.

pub mod payment;
pub mod system;
