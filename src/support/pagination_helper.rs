//! Page-size clamping (`App\Http\Helper\PaginationHelper`).

/// Default number of rows per page.
pub const DEFAULT_PER_PAGE: u64 = 10;

/// Upper bound, so a crafted `?per_page=1000000` cannot exhaust worker memory.
pub const MAX_PER_PAGE: u64 = 100;

pub struct PaginationHelper;

impl PaginationHelper {
    /// Read `per_page` (or `perPage`) from a query string, clamped to `[1, max]`.
    pub fn per_page(query: Option<&str>, default: u64, max: u64) -> u64 {
        query
            .and_then(|raw| raw.trim().parse::<i64>().ok())
            .map_or(default, |requested| requested.clamp(1, max as i64) as u64)
    }
}
