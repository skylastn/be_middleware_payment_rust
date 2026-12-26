//! Value formatting helpers (`App\Http\Helper\FormatHelper`).

use chrono::{Datelike, NaiveDate, Utc};

pub struct FormatHelper;

impl FormatHelper {
    /// Whether a value counts as "not empty", with the PHP helper's semantics.
    ///
    /// `null`, `""`, an empty array, and an empty object are empty; zero is not.
    pub fn is_not_empty(value: &serde_json::Value) -> bool {
        use serde_json::Value;

        match value {
            Value::Null => false,
            Value::String(text) => !text.is_empty(),
            Value::Array(items) => !items.is_empty(),
            Value::Object(map) => !map.is_empty(),
            Value::Bool(flag) => *flag,
            Value::Number(_) => true,
        }
    }

    /// Whether the string looks like an email address, as PHP's `FILTER_VALIDATE_EMAIL`.
    pub fn is_email(email: &str) -> bool {
        let Some((local, domain)) = email.rsplit_once('@') else {
            return false;
        };
        if local.is_empty() || domain.is_empty() || email.contains(char::is_whitespace) {
            return false;
        }
        domain.contains('.') && !domain.starts_with('.') && !domain.ends_with('.')
    }

    /// Whether `haystack` contains `needle`, case-sensitively, as `Str::contains`.
    pub fn contains(haystack: &str, needle: &str) -> bool {
        haystack.contains(needle)
    }

    /// Indonesian month abbreviation to its two-digit number.
    pub fn number_of_month(value: &str) -> &'static str {
        match value.to_uppercase().as_str() {
            "JAN" => "01",
            "FEB" => "02",
            "MAR" => "03",
            "APR" => "04",
            "MEI" => "05",
            "JUN" => "06",
            "JUL" => "07",
            "AGU" => "08",
            "SEP" => "09",
            "OKT" => "10",
            "NOV" => "11",
            "DES" => "12",
            _ => "",
        }
    }

    /// Period label such as `DEC-2026`, as `getPeriode` builds it.
    pub fn periode(date: NaiveDate) -> String {
        const MONTHS: [&str; 12] = [
            "JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC",
        ];
        let month = MONTHS[(date.month0()) as usize];
        format!("{month}-{}", date.year())
    }

    /// Period label for today.
    pub fn periode_now() -> String {
        Self::periode(Utc::now().date_naive())
    }

    /// A random alphanumeric string of `length`, from the same alphabet as PHP.
    pub fn random_string(length: usize) -> String {
        use rand::RngExt as _;

        const CHARSET: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ";

        let mut rng = rand::rng();
        (0..length)
            .map(|_| CHARSET[rng.random_range(0..CHARSET.len())] as char)
            .collect()
    }

    /// Resolve `APP_TIMEZONE` (e.g. `Asia/Jakarta`), falling back to UTC.
    pub fn app_timezone() -> jiff::tz::TimeZone {
        std::env::var("APP_TIMEZONE")
            .ok()
            .map(|value| Self::parse_timezone(&value))
            .unwrap_or(jiff::tz::TimeZone::UTC)
    }

    /// Parse an IANA timezone name, falling back to UTC on blank or invalid input.
    pub fn parse_timezone(raw: &str) -> jiff::tz::TimeZone {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return jiff::tz::TimeZone::UTC;
        }
        jiff::tz::TimeZone::get(trimmed).unwrap_or(jiff::tz::TimeZone::UTC)
    }

    /// Format a UTC `Timestamp` as RFC 3339 / ATOM in the given timezone
    /// (e.g. `2026-12-26T23:23:07+07:00`), matching PHP's `ResponseResource::formatDate`.
    pub fn format_timestamp_in_tz(
        timestamp: jiff::Timestamp,
        tz: &jiff::tz::TimeZone,
    ) -> String {
        timestamp
            .to_zoned_datetime(tz.clone())
            .strftime("%Y-%m-%dT%H:%M:%S%:z")
            .to_string()
    }

    /// Format a UTC `Timestamp` in `APP_TIMEZONE` (e.g. `Asia/Jakarta`).
    pub fn format_timestamp(timestamp: jiff::Timestamp) -> String {
        Self::format_timestamp_in_tz(timestamp, &Self::app_timezone())
    }

    /// Current calendar date formatted as `YYYYMMDD` in `APP_TIMEZONE`.
    pub fn today_compact() -> String {
        jiff::Timestamp::now()
            .to_zoned_datetime(Self::app_timezone())
            .strftime("%Y%m%d")
            .to_string()
    }

    /// Sanitize an uploaded file's name the way `formatFileName` does.
    pub fn format_file_name(original: &str, now: chrono::DateTime<Utc>) -> String {
        let mut parts = original.split('.');
        let stem = parts.next().unwrap_or_default();
        let ext = parts.next().filter(|ext| !ext.is_empty()).unwrap_or("png");

        format!("{stem}_{now}.{ext}")
            .replace(':', "_")
            .replace([' ', '-'], "_")
    }
}
