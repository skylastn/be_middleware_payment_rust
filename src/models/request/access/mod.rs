//! Access request bodies (`app/Model/Request/Access`).

pub mod permission_entry_request;
pub mod permission_request;
pub mod save_access_role_request;

pub use permission_entry_request::PermissionEntry;
pub use permission_request::PermissionRequest;
pub use save_access_role_request::SaveAccessRoleRequest;
