//! A gateway rejection (`App\Exceptions`).

/// A gateway rejects an order with a message and an HTTP code.
#[derive(Debug, thiserror::Error)]
#[error("{message}")]
pub struct GatewayError {
    pub message: String,
    pub code: u16,
}

impl GatewayError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            code: 400,
        }
    }

    pub fn with_code(message: impl Into<String>, code: u16) -> Self {
        Self {
            message: message.into(),
            code,
        }
    }
}

impl From<laravel::Error> for GatewayError {
    fn from(error: laravel::Error) -> Self {
        Self::new(error.to_string())
    }
}
