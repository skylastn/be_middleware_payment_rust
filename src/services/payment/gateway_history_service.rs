//! Live transaction history per gateway (`GatewayHistoryService` +
//! each gateway's `fetchHistory`).
//!
//! Stripe, Xendit, and Midtrans query the gateway; the others report that the
//! inquiry is connected but returns no items, as the PHP services do.

use crate::enums::ProjectSlug;
use crate::models::response::history::{HistoryFilters, HistoryItem, HistoryResult};
use crate::models::PaymentRepository;
use crate::services::GatewayError;

pub struct GatewayHistoryService;

impl GatewayHistoryService {
    /// Fetch the history of a gateway.
    pub async fn fetch(
        slug: ProjectSlug,
        repository: &PaymentRepository,
        filters: &HistoryFilters,
    ) -> Result<HistoryResult, GatewayError> {
        fetch_history(slug, repository, filters).await
    }
}

/// Fetch the history of a gateway.
pub async fn fetch_history(
    slug: ProjectSlug,
    repository: &PaymentRepository,
    filters: &HistoryFilters,
) -> Result<HistoryResult, GatewayError> {
    match slug {
        ProjectSlug::Stripe => stripe(repository, filters).await,
        ProjectSlug::Xendit => xendit(repository, filters).await,
        ProjectSlug::Midtrans => midtrans(repository, filters).await,
        ProjectSlug::Duitku => Ok(stub("Duitku", "Duitku live transaction inquiry is connected.")),
        ProjectSlug::Spnpay => Ok(stub("SPNPay", "SPNPay live transaction inquiry is connected.")),
        ProjectSlug::Paprika => Ok(stub("Paprika", "Paprika SNAP QR live transaction inquiry is connected.")),
        ProjectSlug::BankAgi => Err(GatewayError::new(
            "Live transaction history inquiry is not supported for gateway 'bank_agi'",
        )),
    }
}

fn stub(gateway: &str, message: &str) -> HistoryResult {
    HistoryResult {
        gateway: gateway.to_owned(),
        has_more: false,
        total: 0,
        items: Vec::new(),
        message: Some(message.to_owned()),
    }
}

/// Day bounds of a filter, in UTC.
fn day_bounds(filters: &HistoryFilters) -> (Option<jiff::Timestamp>, Option<jiff::Timestamp>) {
    let start = filters
        .start_date
        .as_deref()
        .and_then(|value| parse_day(value, false));
    let end = filters
        .end_date
        .as_deref()
        .and_then(|value| parse_day(value, true));

    (start, end)
}

fn parse_day(value: &str, is_end: bool) -> Option<jiff::Timestamp> {
    let date: jiff::civil::Date = value
        .split([' ', 'T'])
        .next()
        .unwrap_or(value)
        .parse()
        .ok()?;
    let time = if is_end {
        jiff::civil::Time::new(23, 59, 59, 0).ok()?
    } else {
        jiff::civil::Time::midnight()
    };

    jiff::civil::DateTime::from_parts(date, time)
        .to_zoned_datetime(crate::support::FormatHelper::app_timezone())
        .ok()
        .map(|zoned| zoned.timestamp())
}

/// `StripeService::fetchHistory`: list PaymentIntents.
async fn stripe(repository: &PaymentRepository, filters: &HistoryFilters) -> Result<HistoryResult, GatewayError> {
    let secret_key = repository
        .credential_str("stripe_secretkey")
        .ok_or_else(|| GatewayError::new("Missing stripe_secretkey in repository configuration"))?
        .to_owned();

    let limit = filters.limit.min(100);
    let mut params: Vec<(String, String)> = vec![("limit".into(), limit.to_string())];
    if let Some(starting_after) = &filters.starting_after {
        params.push(("starting_after".into(), starting_after.clone()));
    }
    if let Some(ending_before) = &filters.ending_before {
        params.push(("ending_before".into(), ending_before.clone()));
    }
    let (start, end) = day_bounds(filters);
    if let Some(start) = start {
        params.push(("created[gte]".into(), start.as_second().to_string()));
    }
    if let Some(end) = end {
        params.push(("created[lte]".into(), end.as_second().to_string()));
    }

    let url = format!("https://api.stripe.com/v1/payment_intents?{}", encode(&params));
    let response = laravel::http::client::get(url)
        .header("Authorization", format!("Bearer {secret_key}"))
        .header("Accept", "application/json")
        .send()
        .await
        .map_err(|error| GatewayError::new(format!("Stripe request failed: {error}")))?;

    let decoded: serde_json::Value = serde_json::from_str(&response.text())
        .map_err(|_| GatewayError::new("Stripe returned an invalid response"))?;

    let mut items = Vec::new();
    for intent in decoded.get("data").and_then(serde_json::Value::as_array).cloned().unwrap_or_default() {
        let currency = intent
            .get("currency")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("usd")
            .to_lowercase();
        let divisor = if ["idr", "jpy", "krw", "vnd"].contains(&currency.as_str()) { 1.0 } else { 100.0 };
        let amount = intent.get("amount").and_then(serde_json::Value::as_f64).unwrap_or(0.0) / divisor;

        let id = intent.get("id").and_then(serde_json::Value::as_str).unwrap_or("-").to_owned();
        let reference = intent
            .pointer("/metadata/reference")
            .and_then(serde_json::Value::as_str)
            .unwrap_or(&id)
            .to_owned();
        let payment_method = intent
            .get("payment_method_types")
            .and_then(serde_json::Value::as_array)
            .map(|types| {
                types
                    .iter()
                    .filter_map(serde_json::Value::as_str)
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .filter(|joined| !joined.is_empty())
            .unwrap_or_else(|| String::from("card"));
        let customer = intent
            .get("receipt_email")
            .or_else(|| intent.get("customer"))
            .and_then(serde_json::Value::as_str)
            .unwrap_or("-")
            .to_owned();
        let created_at = intent
            .get("created")
            .and_then(serde_json::Value::as_i64)
            .and_then(|seconds| jiff::Timestamp::from_second(seconds).ok())
            .map(|timestamp| timestamp.strftime("%Y-%m-%d %H:%M:%S").to_string());

        items.push(HistoryItem {
            id,
            reference,
            amount,
            currency: currency.to_uppercase(),
            status: intent
                .get("status")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_uppercase(),
            payment_method,
            customer,
            created_at,
            raw: intent,
        });
    }

    Ok(HistoryResult {
        gateway: String::from("Stripe"),
        has_more: decoded.get("has_more").and_then(serde_json::Value::as_bool).unwrap_or(false),
        total: items.len(),
        items,
        message: None,
    })
}

/// `XenditService::fetchHistory`: list invoices.
async fn xendit(repository: &PaymentRepository, filters: &HistoryFilters) -> Result<HistoryResult, GatewayError> {
    use base64::Engine as _;

    let secret_key = repository
        .credential_str("xendit_secretkey")
        .ok_or_else(|| GatewayError::new("Missing xendit_secretkey in repository configuration"))?
        .to_owned();

    let limit = filters.limit;
    let mut params: Vec<(String, String)> = vec![("limit".into(), limit.min(50).to_string())];
    let (start, end) = day_bounds(filters);
    if let Some(start) = start {
        params.push(("created_after".into(), start.to_string()));
    }
    if let Some(end) = end {
        params.push(("created_before".into(), end.to_string()));
    }

    let url = format!("https://api.xendit.co/v2/invoices?{}", encode(&params));
    let authorization = format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(format!("{secret_key}:"))
    );

    let response = laravel::http::client::get(url)
        .header("Authorization", authorization)
        .header("Accept", "application/json")
        .send()
        .await
        .map_err(|error| GatewayError::new(format!("Xendit request failed: {error}")))?;

    let decoded: serde_json::Value = serde_json::from_str(&response.text())
        .map_err(|_| GatewayError::new("Xendit returned an invalid response"))?;

    let invoices = match &decoded {
        serde_json::Value::Array(items) => items.clone(),
        other => other.get("data").and_then(serde_json::Value::as_array).cloned().unwrap_or_default(),
    };

    let mut items = Vec::new();
    for invoice in &invoices {
        let id = invoice.get("id").and_then(serde_json::Value::as_str).unwrap_or("-").to_owned();
        let reference = invoice
            .get("external_id")
            .and_then(serde_json::Value::as_str)
            .unwrap_or(&id)
            .to_owned();
        let customer = invoice
            .get("payer_email")
            .or_else(|| invoice.pointer("/customer/email"))
            .and_then(serde_json::Value::as_str)
            .unwrap_or("-")
            .to_owned();
        let created_at = invoice
            .get("created")
            .and_then(serde_json::Value::as_str)
            .and_then(|value| value.parse::<jiff::Timestamp>().ok())
            .map(|timestamp| timestamp.strftime("%Y-%m-%d %H:%M:%S").to_string());

        items.push(HistoryItem {
            id,
            reference,
            amount: invoice.get("amount").and_then(serde_json::Value::as_f64).unwrap_or(0.0),
            currency: invoice
                .get("currency")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("IDR")
                .to_uppercase(),
            status: invoice
                .get("status")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("PENDING")
                .to_uppercase(),
            payment_method: invoice
                .get("payment_method")
                .or_else(|| invoice.get("payment_channel"))
                .and_then(serde_json::Value::as_str)
                .unwrap_or("INVOICE")
                .to_owned(),
            customer,
            created_at,
            raw: invoice.clone(),
        });
    }

    Ok(HistoryResult {
        gateway: String::from("Xendit"),
        has_more: items.len() as u64 >= limit,
        total: items.len(),
        items,
        message: None,
    })
}

/// `MidtransService::fetchHistory`: the transaction history page.
async fn midtrans(repository: &PaymentRepository, filters: &HistoryFilters) -> Result<HistoryResult, GatewayError> {
    use base64::Engine as _;

    let server_key = repository
        .credential_str("midtrans_serverkey")
        .ok_or_else(|| GatewayError::new("Missing midtrans_serverkey in repository configuration"))?
        .to_owned();

    let is_sandbox = repository.mode == crate::enums::PaymentModeType::Sandbox || server_key.starts_with("SB-");
    let base_url = if is_sandbox {
        "https://api.sandbox.midtrans.com"
    } else {
        "https://api.midtrans.com"
    };
    let limit = filters.limit.clamp(1, 50);
    let page = filters.page.max(1);
    let authorization = format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(format!("{server_key}:"))
    );

    let url = format!("{base_url}/v2/history?page={page}&per_page={limit}");
    let mut items = Vec::new();

    // The PHP service swallows a failed inquiry and returns what it has.
    if let Ok(response) = laravel::http::client::get(url)
        .header("Authorization", authorization)
        .header("Accept", "application/json")
        .send()
        .await
        && let Ok(decoded) = serde_json::from_str::<serde_json::Value>(&response.text())
    {
        let records = decoded
            .get("records")
            .or_else(|| decoded.get("data"))
            .and_then(serde_json::Value::as_array)
            .cloned()
            .unwrap_or_default();

        for row in records {
            let id = row
                .get("transaction_id")
                .or_else(|| row.get("order_id"))
                .and_then(serde_json::Value::as_str)
                .unwrap_or("-")
                .to_owned();
            let reference = row
                .get("order_id")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("-")
                .to_owned();
            let amount = row
                .get("gross_amount")
                .and_then(|value| match value {
                    serde_json::Value::String(text) => text.parse().ok(),
                    other => other.as_f64(),
                })
                .unwrap_or(0.0);

            items.push(HistoryItem {
                id,
                reference,
                amount,
                currency: row
                    .get("currency")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("IDR")
                    .to_uppercase(),
                status: row
                    .get("transaction_status")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("PENDING")
                    .to_uppercase(),
                payment_method: row
                    .get("payment_type")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("-")
                    .to_owned(),
                customer: row
                    .pointer("/customer_details/email")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("-")
                    .to_owned(),
                created_at: row
                    .get("transaction_time")
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_owned),
                raw: row,
            });
        }
    }

    Ok(HistoryResult {
        gateway: String::from("Midtrans"),
        has_more: items.len() as u64 >= limit,
        total: items.len(),
        items,
        message: None,
    })
}

/// Percent-encode query pairs, as PHP's `http_build_query`.
fn encode(params: &[(String, String)]) -> String {
    let mut serializer = url::form_urlencoded::Serializer::new(String::new());
    for (key, value) in params {
        serializer.append_pair(key, value);
    }

    serializer.finish()
}
