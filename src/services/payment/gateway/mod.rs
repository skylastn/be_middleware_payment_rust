//! Gateway adapters, one module per provider (`app/Services/Payment/*Service`).
//!
//! Every adapter follows the same implicit contract from the PHP services:
//! create an order (gateway-named method), `callback`, `check_status`, and,
//! where the gateway supports it, `fetch_history`.

pub mod bank_agi;
pub mod duitku;
pub mod midtrans;
pub mod paprika;
pub mod paprika_snap;
pub mod spnpay;
pub mod status;
pub mod stripe;
pub mod xendit;

use laravel::numeric::Decimal;

use crate::enums::{PaymentModeType, ProjectSlug};
use crate::exceptions::GatewayError;
use crate::models::request::payment::OrderRequest;
use crate::models::response::gateway::OrderCreationResult;
use crate::models::{Order, Project};


impl OrderRequest {
    /// Read the shared fields from the merchant payload.
    pub fn from_payload(payload: &serde_json::Value) -> Self {
        let text = |key: &str| {
            payload.get(key).and_then(|value| match value {
                serde_json::Value::String(text) => Some(text.clone()),
                serde_json::Value::Number(number) => Some(number.to_string()),
                serde_json::Value::Bool(flag) => Some(flag.to_string()),
                _ => None,
            })
        };
        let number = |key: &str| {
            payload.get(key).and_then(|value| match value {
                serde_json::Value::Number(number) => number.as_f64(),
                serde_json::Value::String(text) => text.parse::<f64>().ok(),
                _ => None,
            })
        };

        let mode = text("mode")
            .and_then(|mode| PaymentModeType::from_name(Some(&mode)))
            .unwrap_or(PaymentModeType::Sandbox);

        Self {
            mode,
            payment_repository_id: text("paymentRepositoryId").or_else(|| text("paymentGatewayId")),
            merchant_order_id: text("merchantOrderId").unwrap_or_default(),
            amount: number("paymentAmount").unwrap_or(0.0),
            payment_method: text("paymentMethod").or_else(|| text("payment_method")),
            product_details: text("productDetails"),
            email: text("email"),
            phone: text("phone"),
            address: text("address"),
            first_name: text("firstName"),
            last_name: text("lastName"),
            customer_va_name: text("customerVaName"),
            name: text("name"),
            return_url: text("returnUrl").or_else(|| text("return_url")),
            expiry_period: number("expiryPeriod").map(|value| value as i64),
            version: text("version"),
            currency: text("currency"),
            raw: payload.clone(),
        }
    }

    /// `trim(firstName . ' ' . lastName)`, or the fallback names.
    pub fn customer_name(&self) -> Option<String> {
        let joined = format!(
            "{} {}",
            self.first_name.as_deref().unwrap_or_default(),
            self.last_name.as_deref().unwrap_or_default()
        );
        let trimmed = joined.trim();

        if trimmed.is_empty() {
            self.customer_va_name.clone().or_else(|| self.name.clone())
        } else {
            Some(trimmed.to_owned())
        }
    }

    /// The order reference: `{project.type}-{merchantOrderId}`.
    pub fn reference(&self, project: &Project) -> String {
        format!("{}-{}", project.r#type, self.merchant_order_id)
    }

    /// The amount as the decimal column stores it.
    pub fn amount_decimal(&self) -> Decimal {
        self.amount
            .to_string()
            .parse::<Decimal>()
            .unwrap_or_else(|_| Decimal::from(0_i64))
    }
}

/// Route an order creation to the adapter of a gateway.
///
/// This is the strategy router of `OrderController::store`: the project's slug
/// decides which adapter runs.
pub async fn create_order(
    slug: ProjectSlug,
    project: &Project,
    payload: &serde_json::Value,
) -> Result<(Order, OrderCreationResult), GatewayError> {
    let request = OrderRequest::from_payload(payload);

    // An adapter writes the order, then may still fail (a rejected bank call,
    // a bad response). The PHP controller wraps the call in a DB transaction,
    // so a failure rolls the row back instead of leaving a half-written order.
    let connection = laravel::db::default_connection()
        .map_err(|error| GatewayError::new(error.to_string()))?;

    // The transaction only carries `laravel::Error`, so the adapter's own
    // `GatewayError` (message and HTTP code) is parked here and restored
    // afterwards: the merchant sees exactly what the adapter returned.
    let mut failure: Option<GatewayError> = None;

    let written = connection
        .transaction(async |_connection| {
            let result = match slug {
                ProjectSlug::Xendit => xendit::create_order(project, &request).await,
                ProjectSlug::Midtrans => midtrans::create_order(project, &request).await,
                ProjectSlug::Duitku => duitku::create_order(project, &request).await,
                ProjectSlug::Spnpay => spnpay::create_order(project, &request).await,
                ProjectSlug::Stripe => stripe::create_order(project, &request).await,
                ProjectSlug::Paprika => paprika::create_order(project, &request).await,
                ProjectSlug::BankAgi => bank_agi::create_order(project, &request).await,
            };

            result.map_err(|error| {
                let message = error.message.clone();
                failure = Some(error);
                laravel::Error::msg(message)
            })
        })
        .await;

    written.map_err(|error| failure.unwrap_or_else(|| GatewayError::new(error.to_string())))
}

/// Attach a payment method / generated QRIS to an existing order inside a DB
/// transaction (used by both `/api/client/order/createPayment` and
/// `/api/payment/createPayment`).
pub async fn create_order_payment(
    slug: ProjectSlug,
    project: &Project,
    payload: &serde_json::Value,
    existing_order: &Order,
) -> Result<(Order, OrderCreationResult), GatewayError> {
    let request = OrderRequest::from_payload(payload);
    let connection = laravel::db::default_connection()
        .map_err(|error| GatewayError::new(error.to_string()))?;

    let mut failure: Option<GatewayError> = None;
    let written = connection
        .transaction(async |_connection| {
            let result = match slug {
                ProjectSlug::Duitku => duitku::create_order_payment(project, payload, existing_order).await,
                ProjectSlug::Spnpay => spnpay::create_order_payment(project, payload, existing_order).await,
                ProjectSlug::Stripe => stripe::create_order(project, &request).await,
                ProjectSlug::Paprika => paprika::create_order(project, &request).await,
                ProjectSlug::BankAgi => bank_agi::create_order_with_existing(project, &request, Some(existing_order)).await,
                other => Err(GatewayError::new(format!(
                    "Unsupported payment gateway for client checkout: {}",
                    other.as_str()
                ))),
            };

            result.map_err(|error| {
                let message = error.message.clone();
                failure = Some(error);
                laravel::Error::msg(message)
            })
        })
        .await;

    written.map_err(|error| failure.unwrap_or_else(|| GatewayError::new(error.to_string())))
}
