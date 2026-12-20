//! Backoffice access resources (`App\Enums\AccessResource`).

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, laravel::Enum)]
#[serde(rename_all = "snake_case")]
pub enum AccessResource {
    Dashboard,
    Order,
    Project,
    PaymentGateway,
    Repository,
    PaymentMethod,
    PaymentCategory,
    Uat,
    Queue,
    GatewayHistory,
    Log,
    Setting,
}

impl AccessResource {
    pub const ALL: [Self; 12] = [
        Self::Dashboard,
        Self::Order,
        Self::Project,
        Self::PaymentGateway,
        Self::Repository,
        Self::PaymentMethod,
        Self::PaymentCategory,
        Self::Uat,
        Self::Queue,
        Self::GatewayHistory,
        Self::Log,
        Self::Setting,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Dashboard => "dashboard",
            Self::Order => "order",
            Self::Project => "project",
            Self::PaymentGateway => "payment_gateway",
            Self::Repository => "repository",
            Self::PaymentMethod => "payment_method",
            Self::PaymentCategory => "payment_category",
            Self::Uat => "uat",
            Self::Queue => "queue",
            Self::GatewayHistory => "gateway_history",
            Self::Log => "log",
            Self::Setting => "setting",
        }
    }

    pub fn values() -> Vec<&'static str> {
        Self::ALL.iter().map(|resource| resource.as_str()).collect()
    }

    /// Parse a resource name or one of the route-style aliases.
    pub fn from_name(value: &str) -> Option<Self> {
        match value.trim().to_lowercase().as_str() {
            "orders" => Some(Self::Order),
            "projects" => Some(Self::Project),
            "payment-gateways" | "payment_gateways" | "gateway" => Some(Self::PaymentGateway),
            "payment-repositories" | "payment_repositories" | "repositories" => Some(Self::Repository),
            "payment-methods" | "payment_methods" | "methods" => Some(Self::PaymentMethod),
            "payment-categories" | "payment_categories" | "categories" => Some(Self::PaymentCategory),
            "uat-testing" | "uat_testing" => Some(Self::Uat),
            "gateway-history" | "gateway_history" => Some(Self::GatewayHistory),
            "logs" | "log-viewer" | "log_viewer" => Some(Self::Log),
            "settings" => Some(Self::Setting),
            other => Self::ALL.into_iter().find(|resource| resource.as_str() == other),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Dashboard => "Dashboard",
            Self::Order => "Orders",
            Self::Project => "Projects",
            Self::PaymentGateway => "Payment Gateways",
            Self::Repository => "Payment Repositories",
            Self::PaymentMethod => "Payment Methods",
            Self::PaymentCategory => "Payment Categories",
            Self::Uat => "UAT Test",
            Self::Queue => "Queue",
            Self::GatewayHistory => "Gateway History",
            Self::Log => "System Logs",
            Self::Setting => "Settings",
        }
    }

    /// Sidebar item key used by the backoffice shell.
    pub fn nav_key(self) -> &'static str {
        match self {
            Self::Dashboard => "dashboard",
            Self::Order => "orders",
            Self::Project => "projects",
            Self::PaymentGateway => "payment-gateways",
            Self::Repository => "payment-repositories",
            Self::PaymentMethod => "payment-methods",
            Self::PaymentCategory => "payment-categories",
            Self::Uat => "uat-testing",
            Self::Queue => "queue",
            Self::GatewayHistory => "gateway-history",
            Self::Log => "logs",
            Self::Setting => "settings",
        }
    }

    /// Whether the resource's data can be narrowed to specific records.
    pub fn supports_targets(self) -> bool {
        matches!(self, Self::Repository | Self::Project | Self::Order)
    }

    pub fn targetable_values() -> Vec<&'static str> {
        Self::ALL
            .iter()
            .filter(|resource| resource.supports_targets())
            .map(|resource| resource.as_str())
            .collect()
    }
}
