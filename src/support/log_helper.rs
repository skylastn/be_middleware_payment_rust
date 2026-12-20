//! Log redaction and project log tables (`App\Http\Helper\LogHelper`).
//!
//! Credentials never reach the logs: every key in [`SENSITIVE_KEYS`] is
//! replaced by `***REDACTED***`, including keys nested in JSON strings and in
//! pre-formatted `Name: value` header strings.

use serde_json::{Map, Value, json};

/// Keys whose values are redacted, normalized by removing `-`, `_`, `.` and spaces.
pub const SENSITIVE_KEYS: &[&str] = &[
    "authorization",
    "token",
    "accesstoken",
    "access_token",
    "password",
    "secret",
    "secretkey",
    "clientsecret",
    "clientkey",
    "serverkey",
    "webhooksecret",
    "apikey",
    "apisecret",
    "signature",
    "onkey",
    "ontoken",
    "onsignature",
    "xsignature",
    "xpartnerid",
    "xexternalid",
    "client_secret",
    "bank_client_secret",
    "private_key",
    "duitku_mk",
    "duitku_mc",
    "spnpay_secretkey",
    "spnpay_token",
    "xendit_secretkey",
    "xendit_tokencallback",
    "midtrans_serverkey",
    "stripe_secretkey",
    "stripe_webhooksecret",
    "api_secret_paprika",
];

pub const REDACTED: &str = "***REDACTED***";

pub struct LogHelper;

impl LogHelper {
    /// Recursively redact sensitive keys from any JSON value.
    pub fn redact_sensitive_data(value: &Value) -> Value {
        match value {
            Value::Object(map) => {
                let mut cleaned = Map::with_capacity(map.len());
                for (key, item) in map {
                    if Self::is_sensitive_key(key) {
                        cleaned.insert(key.clone(), json!(REDACTED));
                    } else {
                        cleaned.insert(key.clone(), Self::redact_sensitive_data(item));
                    }
                }
                Value::Object(cleaned)
            }
            Value::Array(items) => {
                Value::Array(items.iter().map(Self::redact_sensitive_data).collect())
            }
            Value::String(text) => Self::redact_string(text),
            other => other.clone(),
        }
    }

    /// Redact a string: JSON is decoded and redacted by key, and a
    /// `Name: value` header line is redacted when `Name` is sensitive.
    fn redact_string(text: &str) -> Value {
        let trimmed = text.trim();

        if (trimmed.starts_with('{') || trimmed.starts_with('['))
            && let Ok(decoded) = serde_json::from_str::<Value>(text)
        {
            return json!(Self::redact_sensitive_data(&decoded).to_string());
        }

        if let Some((name, _value)) = trimmed.split_once([':', '=']) {
            let name = name.trim();
            if Self::is_sensitive_key(name) {
                return json!(format!("{name}: {REDACTED}"));
            }
        }

        Value::String(text.to_owned())
    }

    /// Compare keys ignoring case and `-`, `_`, `.`, and space separators, so
    /// `on-signature`, `on_signature`, and `On-Signature` all match.
    pub fn is_sensitive_key(key: &str) -> bool {
        let normalized = normalize(key);

        SENSITIVE_KEYS.iter().any(|sensitive| normalize(sensitive) == normalized)
    }
}

fn normalize(key: &str) -> String {
    key.to_lowercase()
        .chars()
        .filter(|character| !matches!(character, '-' | '_' | '.' | ' '))
        .collect()
}
