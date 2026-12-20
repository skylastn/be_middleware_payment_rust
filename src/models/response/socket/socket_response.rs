//! The decoded socket answer (`SocketService`).

/// The decoded answer of the socket service.
#[derive(Debug, Clone, serde::Serialize, PartialEq)]
pub struct SocketResponse {
    pub status: Option<bool>,
    pub message: Option<String>,
    pub data: Option<serde_json::Value>,
}
