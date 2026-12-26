//! The answer of an order-creation call (`OrderCreationResult`).

use crate::enums::ProjectSlug;

/// What an adapter returns to the merchant: a message, the checkout link, and
/// the gateway's own payload.
#[derive(Debug, Clone, serde::Serialize)]
pub struct OrderCreationResult {
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    pub data: serde_json::Value,
}

impl OrderCreationResult {
    /// Format the HTTP `data` payload to match the Laravel PHP services.
    ///
    /// - `BankAgi`: `self.data` is already `{ reference, link, qr_string, result, message }`.
    /// - `Stripe`: flatten `{ reference, merchantOrderId, status, ..., data }` with `message` and `link`.
    /// - `Paprika`, `Midtrans`, `Duitku`, `Spnpay`: expose the gateway payload under `result`
    ///   (flattening `self.data` when it already contains `result`).
    /// - `Xendit` (and others): `{ message, link?, data }`.
    pub fn to_api_payload(&self, slug: ProjectSlug) -> serde_json::Value {
        match slug {
            ProjectSlug::BankAgi => self.data.clone(),
            ProjectSlug::Stripe => flatten_with_meta(&self.data, &self.message, self.link.as_deref()),
            ProjectSlug::Paprika
            | ProjectSlug::Midtrans
            | ProjectSlug::Duitku
            | ProjectSlug::Spnpay => {
                if self.data.as_object().is_some_and(|obj| obj.contains_key("result")) {
                    return flatten_with_meta(&self.data, &self.message, self.link.as_deref());
                }

                let mut map = serde_json::Map::new();
                map.insert("message".to_owned(), serde_json::Value::String(self.message.clone()));
                if let Some(link) = &self.link {
                    map.insert("link".to_owned(), serde_json::Value::String(link.clone()));
                }
                map.insert("result".to_owned(), self.data.clone());
                serde_json::Value::Object(map)
            }
            _ => serde_json::to_value(self).unwrap_or(serde_json::Value::Null),
        }
    }
}

fn flatten_with_meta(
    data: &serde_json::Value,
    message: &str,
    link: Option<&str>,
) -> serde_json::Value {
    let mut map = data.as_object().cloned().unwrap_or_default();
    map.entry("message")
        .or_insert_with(|| serde_json::Value::String(message.to_owned()));
    if let Some(link) = link {
        map.entry("link")
            .or_insert_with(|| serde_json::Value::String(link.to_owned()));
    }
    serde_json::Value::Object(map)
}
