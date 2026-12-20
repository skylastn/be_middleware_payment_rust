//! A PHP array key, int or string.

/// A PHP array key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PhpKey {
    Int(i64),
    String(String),
}
