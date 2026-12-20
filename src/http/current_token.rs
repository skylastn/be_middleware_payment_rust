//! The token of the current request (`CurrentToken`).

/// Extension key holding the token used by this request, so logout can revoke it.
#[derive(Clone, Debug)]
pub struct CurrentToken(pub String);
