//! A payout failure (`App\Exceptions`).

/// A payout error with the code the API reports.
#[derive(Debug, thiserror::Error)]
#[error("{message}")]
pub struct PayoutError {
    pub message: String,
    pub code: u16,
}

impl PayoutError {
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

impl From<laravel::Error> for PayoutError {
    fn from(error: laravel::Error) -> Self {
        Self::new(error.to_string())
    }
}
