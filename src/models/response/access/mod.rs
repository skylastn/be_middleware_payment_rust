//! Access response shapes (`app/Model/Response/Access`).

pub mod access_role_response;
pub mod permission_access_response;
pub mod access_role_summary_response;
pub mod permission_response;
pub mod permissions_response;

pub use access_role_response::AccessRoleResponse;
pub use permission_access_response::PermissionResponse;
pub use access_role_summary_response::AccessRoleSummary;
pub use permission_response::Permission;
pub use permissions_response::Permissions;
