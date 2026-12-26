//! System services (`app/Services/System`): access control, admin auth,
//! projects, the dashboard, the queue monitor, and Redis.

pub mod access_service;
pub mod admin_auth_service;
pub mod branding_service;
pub mod dashboard_service;
pub mod google_auth_service;
pub mod project_service;
pub mod queue_monitor_service;
pub mod redis_service;
pub mod token_service;

pub use access_service::AccessService;
pub use admin_auth_service::AdminAuthService;
pub use branding_service::{BrandingConfig, BrandingService};
pub use dashboard_service::DashboardService;
pub use google_auth_service::GoogleAuthService;
pub use project_service::ProjectService;
pub use queue_monitor_service::QueueMonitorService;
pub use redis_service::RedisService;
pub use token_service::TokenService;
