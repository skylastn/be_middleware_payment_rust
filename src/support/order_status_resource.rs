//! Status normalization per gateway (`OrderStatusResource`).
//!
//! Each gateway speaks its own status vocabulary. These functions turn a raw
//! gateway payload into one normalized view, byte for byte as the PHP
//! resource does, so the checkout and the backoffice show the same thing.
//!
//! They are pure: the network call that fetches `raw` lives in the adapters.

use serde_json::Value;

use crate::enums::{OrderStatus, ProjectSlug};
use crate::models::Order;

/// Currencies Stripe charges in whole units.
pub const STRIPE_ZERO_DECIMAL_CURRENCIES: &[&str] = &[
    "bif", "clp", "djf", "gnf", "jpy", "kmf", "krw", "mga", "pyg", "rwf", "ugx", "vnd", "vuv", "xaf", "xof", "xpf",
];

/// The normalized status of an order as one gateway reports it.
#[derive(Debug, Clone, PartialEq)]
pub struct NormalizedStatus {
    pub status: OrderStatus,
    pub gateway_status: Option<String>,
    pub gateway_reference: Option<String>,
    pub amount: f64,
    pub currency: String,
    pub payment_method: Option<String>,
    pub paid_at: Option<String>,
}

impl NormalizedStatus {
    /// Serialize as the API resource does.
    pub fn to_json(&self, order: &Order, gateway: ProjectSlug, raw: &Value) -> Value {
        serde_json::json!({
            "reference": order.reference,
            "merchant_order_id": order.merchant_order_id(),
            "gateway": gateway.as_str(),
            "status": self.status.as_str(),
            "gateway_status": self.gateway_status,
            "gateway_reference": self.gateway_reference,
            "amount": self.amount,
            "currency": self.currency,
            "payment_method": self.payment_method,
            "paid_at": self.paid_at,
            "raw": raw,
        })
    }
}

/// Normalize a raw gateway payload for an order.
pub fn normalize(order: &Order, gateway: ProjectSlug, raw: &Value) -> NormalizedStatus {
    match gateway {
        ProjectSlug::Duitku => normalize_duitku(order, raw),
        ProjectSlug::Midtrans => normalize_midtrans(order, raw),
        ProjectSlug::Xendit => normalize_xendit(order, raw),
        ProjectSlug::Stripe => normalize_stripe(order, raw),
        ProjectSlug::BankAgi => normalize_bank_agi(order, raw),
        _ => fallback(order),
    }
}

/// The status every gateway starts from.
fn fallback(order: &Order) -> NormalizedStatus {
    NormalizedStatus {
        status: order.status.unwrap_or(OrderStatus::Pending),
        gateway_status: None,
        gateway_reference: order.gateway_reference.clone(),
        amount: order.amount.to_f64().unwrap_or(0.0),
        currency: String::from("IDR"),
        payment_method: order.payment_method.clone(),
        paid_at: None,
    }
}

fn normalize_duitku(order: &Order, raw: &Value) -> NormalizedStatus {
    let status_code = raw.get("statusCode").map(scalar_to_string);
    let status_message = raw.get("statusMessage").map(scalar_to_string);

    let status = match status_code.as_deref() {
        Some("00") => OrderStatus::Success,
        Some("01") => OrderStatus::Pending,
        Some("02") => {
            if status_message
                .as_deref()
                .is_some_and(|message| message.to_lowercase().contains("expire"))
            {
                OrderStatus::Expired
            } else {
                OrderStatus::Failed
            }
        }
        _ => order.status.unwrap_or(OrderStatus::Pending),
    };

    NormalizedStatus {
        status,
        gateway_status: status_code.or(status_message),
        gateway_reference: string_or_null(raw.get("reference")).or(order.gateway_reference.clone()),
        amount: number_or(raw.get("amount"), order.amount.to_f64().unwrap_or(0.0)),
        currency: String::from("IDR"),
        payment_method: order.payment_method.clone(),
        paid_at: if status == OrderStatus::Success {
            parse_date(raw.get("paidAt").or(raw.get("paymentTime")))
        } else {
            None
        },
    }
}

fn normalize_midtrans(order: &Order, raw: &Value) -> NormalizedStatus {
    let tx_status = string_or_null(raw.get("transaction_status"))
        .unwrap_or_default()
        .to_lowercase();
    let payment_type = string_or_null(raw.get("payment_type"))
        .unwrap_or_default()
        .to_lowercase();
    let fraud_status = string_or_null(raw.get("fraud_status"))
        .unwrap_or_default()
        .to_lowercase();

    let status = match tx_status.as_str() {
        "capture" => {
            if payment_type == "credit_card" && fraud_status == "challenge" {
                OrderStatus::Failed
            } else {
                OrderStatus::Success
            }
        }
        "settlement" => OrderStatus::Success,
        "pending" => OrderStatus::Pending,
        "expire" => OrderStatus::Expired,
        "deny" | "cancel" | "failure" => OrderStatus::Failed,
        _ => order.status.unwrap_or(OrderStatus::Pending),
    };

    NormalizedStatus {
        status,
        gateway_status: string_or_null(raw.get("transaction_status"))
            .or_else(|| string_or_null(raw.get("status_code"))),
        gateway_reference: string_or_null(raw.get("transaction_id")).or(order.gateway_reference.clone()),
        amount: number_or(raw.get("gross_amount"), order.amount.to_f64().unwrap_or(0.0)),
        currency: string_or_null(raw.get("currency"))
            .unwrap_or_else(|| String::from("IDR"))
            .to_uppercase(),
        payment_method: string_or_null(raw.get("payment_type")).or(order.payment_method.clone()),
        paid_at: if status == OrderStatus::Success {
            parse_date(raw.get("settlement_time").or(raw.get("transaction_time")))
        } else {
            None
        },
    }
}

fn normalize_xendit(order: &Order, raw: &Value) -> NormalizedStatus {
    let raw_status = string_or_null(raw.get("status"));
    let status = raw_status
        .as_deref()
        .and_then(|status| OrderStatus::from_name(Some(status)))
        .or(order.status)
        .unwrap_or(OrderStatus::Pending);

    NormalizedStatus {
        status,
        gateway_status: raw_status,
        gateway_reference: string_or_null(raw.get("id")).or(order.gateway_reference.clone()),
        amount: number_or(raw.get("amount"), order.amount.to_f64().unwrap_or(0.0)),
        currency: string_or_null(raw.get("currency"))
            .unwrap_or_else(|| String::from("IDR"))
            .to_uppercase(),
        payment_method: string_or_null(raw.get("payment_channel"))
            .or_else(|| string_or_null(raw.get("payment_method")))
            .or(order.payment_method.clone()),
        paid_at: parse_date(raw.get("paid_at")),
    }
}

fn normalize_stripe(order: &Order, raw: &Value) -> NormalizedStatus {
    let object = raw.get("object").and_then(Value::as_str);
    let currency = string_or_null(raw.get("currency"))
        .unwrap_or_else(|| String::from("myr"))
        .to_lowercase();

    let (status, gateway_status, raw_amount) = if object == Some("checkout.session") {
        let payment_status = string_or_null(raw.get("payment_status"));
        let session_status = string_or_null(raw.get("status"));
        let pi_status = raw
            .get("payment_intent")
            .and_then(|intent| intent.get("status"))
            .and_then(Value::as_str)
            .map(str::to_owned);

        let status = if payment_status.as_deref() == Some("paid") {
            OrderStatus::Success
        } else if session_status.as_deref() == Some("expired") {
            OrderStatus::Expired
        } else if pi_status.as_deref() == Some("canceled") {
            OrderStatus::Failed
        } else if session_status.as_deref() == Some("open") || payment_status.as_deref() == Some("unpaid") {
            OrderStatus::Pending
        } else {
            order.status.unwrap_or(OrderStatus::Pending)
        };

        (status, payment_status.or(session_status), raw.get("amount_total").cloned())
    } else {
        let pi_status = string_or_null(raw.get("status"));
        let status = match pi_status.as_deref() {
            Some("succeeded") => OrderStatus::Success,
            Some("canceled") => OrderStatus::Failed,
            Some("requires_payment_method" | "requires_confirmation" | "requires_action" | "processing") => {
                OrderStatus::Pending
            }
            _ => order.status.unwrap_or(OrderStatus::Pending),
        };

        (status, pi_status, raw.get("amount").cloned())
    };

    let mut amount = order.amount.to_f64().unwrap_or(0.0);
    if let Some(raw_amount) = raw_amount.and_then(|value| value.as_f64()) {
        amount = if STRIPE_ZERO_DECIMAL_CURRENCIES.contains(&currency.as_str()) {
            raw_amount
        } else {
            (raw_amount / 100.0 * 100.0).round() / 100.0
        };
    }

    let method = raw
        .get("payment_method_types")
        .and_then(Value::as_array)
        .and_then(|types| types.first())
        .and_then(|value| string_or_null(Some(value)));

    let paid_at = if status == OrderStatus::Success {
        raw.get("created")
            .and_then(Value::as_i64)
            .and_then(|created| jiff::Timestamp::from_second(created).ok())
            .map(crate::support::FormatHelper::format_timestamp)
    } else {
        None
    };

    NormalizedStatus {
        status,
        gateway_status,
        gateway_reference: string_or_null(raw.get("id")).or(order.gateway_reference.clone()),
        amount,
        currency: currency.to_uppercase(),
        payment_method: method.or(order.payment_method.clone()),
        paid_at,
    }
}

fn normalize_bank_agi(order: &Order, raw: &Value) -> NormalizedStatus {
    let tx_status = string_or_null(raw.get("latestTransactionStatus"));
    let status = tx_status
        .as_deref()
        .and_then(crate::http::handlers::bank_agi::map_callback_status)
        .or(order.status)
        .unwrap_or(OrderStatus::Pending);

    let raw_amount = raw.get("amount").and_then(|amount| amount.get("value"));
    let raw_currency = raw
        .get("amount")
        .and_then(|amount| amount.get("currency"))
        .and_then(Value::as_str);

    NormalizedStatus {
        status,
        gateway_status: tx_status,
        gateway_reference: string_or_null(raw.get("originalReferenceNo")).or(order.gateway_reference.clone()),
        amount: number_or(raw_amount, order.amount.to_f64().unwrap_or(0.0)),
        currency: raw_currency.unwrap_or("IDR").to_uppercase(),
        payment_method: order
            .payment_method
            .clone()
            .or_else(|| Some(String::from("qris"))),
        paid_at: parse_date(raw.get("paidTime")),
    }
}

/// A scalar as PHP casts it to string, trimmed to `None` when empty.
fn string_or_null(value: Option<&Value>) -> Option<String> {
    let value = value?;
    let text = scalar_to_string(value);
    let trimmed = text.trim();

    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_owned())
    }
}

/// PHP `(string)` of a JSON scalar.
fn scalar_to_string(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Number(number) => number.to_string(),
        Value::Bool(flag) => {
            if *flag {
                String::from("1")
            } else {
                String::new()
            }
        }
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// A numeric value, or the fallback.
fn number_or(value: Option<&Value>, fallback: f64) -> f64 {
    match value {
        Some(Value::Number(number)) => number.as_f64().unwrap_or(fallback),
        Some(Value::String(text)) => text.trim().parse().unwrap_or(fallback),
        _ => fallback,
    }
}

/// Parse a date string into the ISO-8601 form the API returns.
fn parse_date(value: Option<&Value>) -> Option<String> {
    let text = value?.as_str()?.trim();
    if text.is_empty() {
        return None;
    }

    text.parse::<jiff::Timestamp>()
        .ok()
        .map(crate::support::FormatHelper::format_timestamp)
}
