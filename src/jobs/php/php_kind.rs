//! How one field is stored in PHP.

/// How one field is stored in PHP.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PhpKind {
    /// A scalar or array, stored as-is.
    Plain,
    /// A backed enum, stored as `E:{len}:"App\Enums\OrderStatus:SUCCESS";`.
    Enum(&'static str),
}
