//! A failed backoffice authentication step (`App\Exceptions`).

/// A failed admin authentication step.
#[derive(Debug, thiserror::Error)]
pub enum AuthError {
    /// The request is malformed or the credentials are wrong.
    #[error("{0}")]
    Validation(String),
    /// The account cannot use the backoffice.
    #[error("{0}")]
    Unauthorized(String),
    /// The account is authenticated externally but denied backoffice access.
    #[error("{0}")]
    Forbidden(String),
}

impl AuthError {
    /// The HTTP status the PHP app answers with.
    pub fn status(&self) -> u16 {
        match self {
            Self::Validation(_) => 422,
            Self::Unauthorized(_) => 401,
            Self::Forbidden(_) => 403,
        }
    }
}
