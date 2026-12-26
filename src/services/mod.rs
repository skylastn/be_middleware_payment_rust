//! The application's services (`app/Services` in the PHP app), grouped by
//! feature: [`payment`] (with its gateway adapters), [`system`], [`socket`],
//! and [`mail`].

pub mod mail;
pub mod payment;
pub mod socket;
pub mod system;

pub use mail::MailService;
pub use payment::{
    CallbackService, GatewayHistoryService, OrderQueryService, OrderService, PaymentDiscoveryService,
    PaymentRepositoryService, PayoutService,
};
pub use crate::exceptions::{AuthError, GatewayError, PayoutError};
pub use socket::SocketService;
pub use system::{
    AccessService, AdminAuthService, BrandingService, DashboardService, ProjectService, QueueMonitorService,
    RedisService, TokenService,
};
