//! The shared order-creation request (`GatewayService`).

use crate::enums::PaymentModeType;

/// The fields every order-creation request shares, read the way the PHP
/// services read them (`$request->field`).
#[derive(Debug, Clone, Default)]
pub struct OrderRequest {
    pub mode: PaymentModeType,
    pub payment_repository_id: Option<String>,
    pub merchant_order_id: String,
    pub amount: f64,
    pub payment_method: Option<String>,
    pub product_details: Option<String>,
    pub email: Option<String>,
    pub phone: Option<String>,
    pub address: Option<String>,
    pub first_name: Option<String>,
    pub last_name: Option<String>,
    pub customer_va_name: Option<String>,
    pub name: Option<String>,
    pub return_url: Option<String>,
    pub expiry_period: Option<i64>,
    pub version: Option<String>,
    pub currency: Option<String>,
    pub raw: serde_json::Value,
}
