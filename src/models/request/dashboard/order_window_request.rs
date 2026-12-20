//! The order window a dashboard query reads.

/// The resolved order filters of a dashboard request.
#[derive(Debug, Clone, Copy)]
pub struct OrderWindow<'a> {
    pub start: laravel::time::Timestamp,
    pub end: laravel::time::Timestamp,
    pub repository_id: Option<&'a str>,
}
