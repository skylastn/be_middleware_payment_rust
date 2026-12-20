//! The answer of an order-creation call (`OrderCreationResult`).

/// What an adapter returns to the merchant: a message, the checkout link, and
/// the gateway's own payload.
#[derive(Debug, Clone, serde::Serialize)]
pub struct OrderCreationResult {
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    pub data: serde_json::Value,
}
