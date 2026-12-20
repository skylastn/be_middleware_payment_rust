//! Application middleware, one file per PHP middleware class.

pub mod authenticate_client_payment_token;
pub mod authenticate_project_token;
pub mod ensure_admin_role;
pub mod ensure_resource_access;
mod handle_inertia_requests;

pub use authenticate_client_payment_token::AuthenticateClientPaymentToken;
pub use authenticate_project_token::AuthenticateProjectToken;
pub use ensure_admin_role::EnsureAdminRole;
pub use ensure_resource_access::EnsureResourceAccess;
pub use handle_inertia_requests::HandleInertiaRequests;
