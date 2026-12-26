//! Bank AGI adapter (`BankAgiService::order`).
//!
//! AGI only supports QRIS: the order asks for a dynamic QR, and the bank
//! answers a QR string plus a bill number that later callbacks match on.

use crate::enums::OrderStatus;
use crate::models::{Order, Project};
use crate::models::request::payment::OrderRequest;
use crate::models::response::gateway::OrderCreationResult;
use crate::exceptions::GatewayError;
use crate::services::{OrderService, PaymentRepositoryService, RedisService};
use crate::support::OrderIdGenerator;

/// Business path of the outbound B2B access-token call.
pub const TOKEN_PATH: &str = "/api/v1/bisnap/access-token";
/// Business path of the QRIS generation call.
pub const GENERATE_PATH: &str = "/snap/api/v1.0/qr/qr-mpm-generate";
/// Business path of the QRIS status query.
pub const QUERY_PATH: &str = "/snap/api/v1.0/qr/qr-mpm-query";
/// SNAP access tokens live for 15 minutes.
pub const TOKEN_TTL: u64 = 900;

/// A required credential.
fn required(repository: &crate::models::PaymentRepository, key: &str) -> Result<String, GatewayError> {
    repository
        .credential_str(key)
        .filter(|value| !value.trim().is_empty())
        .map(str::to_owned)
        .ok_or_else(|| GatewayError::new(format!("AGI {key} is not configured")))
}

/// The HTTPS origin of the bank, validated as the PHP service does.
fn base_url(repository: &crate::models::PaymentRepository) -> Result<String, GatewayError> {
    let url = required(repository, "base_url")?;
    let url = url.trim_end_matches('/').to_owned();

    let parsed = url::Url::parse(&url)
        .map_err(|_| GatewayError::new("AGI base_url must be an HTTPS origin without a path or query"))?;
    if parsed.scheme() != "https"
        || !parsed.path().is_empty() && parsed.path() != "/"
        || parsed.query().is_some()
        || parsed.fragment().is_some()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
    {
        return Err(GatewayError::new(
            "AGI base_url must be an HTTPS origin without a path or query",
        ));
    }

    let allowed_hosts = laravel::config()
        .section::<crate::config::services::Services>()
        .bank_agi_allowed_hosts();
    let host = parsed.host_str().unwrap_or_default().to_lowercase();
    if !allowed_hosts.iter().any(|allowed| allowed.eq_ignore_ascii_case(&host)) {
        return Err(GatewayError::new("AGI base_url host is not allowed"));
    }

    Ok(url)
}

/// Cache key of the outbound access token.
fn token_key(repository: &crate::models::PaymentRepository, url: &str) -> String {
    use sha2::Digest as _;

    let material = serde_json::json!([
        repository.id,
        url,
        repository.credential_str("bank_client_id"),
        repository.credential_str("private_key"),
        repository.credential_str("bank_client_secret"),
    ])
    .to_string();

    format!("bank_agi:outbound_token:{}", hex::encode(sha2::Sha256::digest(material.as_bytes())))
}

/// Obtain (or reuse) the outbound B2B access token, as `getB2BToken`.
async fn b2b_token(repository: &crate::models::PaymentRepository) -> Result<String, GatewayError> {
    let base_url = base_url(repository)?;
    let client_id = required(repository, "bank_client_id")?;
    let private_key = required(repository, "private_key")?;
    let cache_key = token_key(repository, &base_url);

    if let Ok(Some(cached)) = RedisService::get_json::<serde_json::Value>(&cache_key).await {
        let expires_at = cached.get("expires_at").and_then(serde_json::Value::as_i64).unwrap_or(0);
        let token = cached.pointer("/response/accessToken").and_then(serde_json::Value::as_str);
        if expires_at > jiff::Timestamp::now().as_second()
            && let Some(token) = token.filter(|token| !token.is_empty())
        {
            return Ok(token.to_owned());
        }
    }

    let requested_at = jiff::Timestamp::now().as_second();
    let timestamp = laravel::now().strftime("%Y-%m-%dT%H:%M:%S%:z").to_string();
    let signature = crate::support::signature::bank_agi_asymmetric(&client_id, &timestamp, &private_key)
        .map_err(|error| GatewayError::new(error.to_string()))?;

    let response = laravel::http::client::post(format!("{base_url}{TOKEN_PATH}"))
        .header("Content-Type", "application/json")
        .header("X-CLIENT-KEY", client_id)
        .header("X-TIMESTAMP", timestamp)
        .header("X-SIGNATURE", signature)
        .json(serde_json::json!({"grantType": "client_credentials", "additionalInfo": {}}))
        .send()
        .await
        .map_err(|error| GatewayError::new(format!("AGI token request failed: {error}")))?;

    let decoded: serde_json::Value = serde_json::from_str(&response.text())
        .map_err(|_| GatewayError::new("AGI token response is invalid"))?;

    if decoded.get("responseCode").and_then(serde_json::Value::as_str) != Some("2007300") {
        let message = decoded
            .get("responseMessage")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("AGI access token request failed");

        return Err(GatewayError::new(format!("AGI request failed: {message}")));
    }

    let token = decoded
        .get("accessToken")
        .and_then(serde_json::Value::as_str)
        .filter(|token| !token.is_empty())
        .ok_or_else(|| GatewayError::new("AGI access token response is missing accessToken"))?
        .to_owned();

    let expires_in = decoded
        .get("expiresIn")
        .and_then(|value| value.as_str().and_then(|text| text.parse::<i64>().ok()).or_else(|| value.as_i64()))
        .unwrap_or(0);
    let ttl = if expires_in > 0 {
        (expires_in - 5 - (jiff::Timestamp::now().as_second() - requested_at)).clamp(0, 60)
    } else {
        0
    };

    if ttl > 0 {
        let payload = serde_json::json!({
            "response": decoded,
            "expires_at": jiff::Timestamp::now().as_second() + ttl,
        });
        let _ = RedisService::set_json(&cache_key, &payload, Some(ttl as u64)).await;
    }

    Ok(token)
}

/// `DIV` plus eight upper-case hex characters.
fn generate_device_id() -> String {
    use rand::RngExt as _;

    let mut rng = rand::rng();
    let bytes: Vec<u8> = (0..4).map(|_| rng.random::<u8>()).collect();

    format!("DIV{}", hex::encode_upper(bytes))
}

/// The `additionalInfo` object of a request.
fn additional_info(
    repository: &crate::models::PaymentRepository,
    device_id: Option<String>,
) -> Result<serde_json::Value, GatewayError> {
    let mut info = serde_json::Map::new();
    info.insert("merchantUser".into(), serde_json::json!(required(repository, "merchant_user")?));
    info.insert(
        "deviceId".into(),
        serde_json::json!(device_id.unwrap_or_else(generate_device_id)),
    );
    for (key, field) in [("device_id", "deviceId"), ("channel", "channel")] {
        if let Some(value) = repository.credential_str(key).filter(|value| !value.is_empty()) {
            info.insert(field.into(), serde_json::json!(value));
        }
    }

    Ok(serde_json::Value::Object(info))
}

/// Format an amount as AGI expects: no leading zeros, exactly two decimals.
pub fn format_amount(value: &serde_json::Value) -> String {
    let raw = match value {
        serde_json::Value::String(text) => text.clone(),
        serde_json::Value::Number(number) => number.to_string(),
        other => other.to_string(),
    };
    let raw = raw.trim_start_matches('+');
    let mut parts = raw.splitn(2, '.');
    let whole = parts.next().unwrap_or_default().trim_start_matches('0');
    let fraction = parts.next().unwrap_or_default();

    format!("{}.{:0<2}", if whole.is_empty() { "0" } else { whole }, fraction)
}

/// Reuse the deviceId persisted on the order so follow-up calls are seen
/// by AGI as coming from the same device as the original request.
fn device_id_from_order(order: &Order) -> Option<String> {
    let raw = order.request.as_deref()?;
    let decoded: serde_json::Value = serde_json::from_str(raw).ok()?;
    decoded
        .pointer("/additionalInfo/deviceId")
        .and_then(serde_json::Value::as_str)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

/// Create a QRIS order through AGI.
pub async fn create_order(
    project: &Project,
    request: &OrderRequest,
) -> Result<(Order, OrderCreationResult), GatewayError> {
    create_order_with_existing(project, request, None).await
}

/// Create a QRIS order through AGI, or attach a generated QRIS to an existing
/// unpaid order (mirroring `BankAgiService::order($request, $project, $existingOrder)`).
pub async fn create_order_with_existing(
    project: &Project,
    request: &OrderRequest,
    existing_order: Option<&Order>,
) -> Result<(Order, OrderCreationResult), GatewayError> {
    let mut locked_existing: Option<Order> = None;
    let mut merged_merchant_order_id = request.merchant_order_id.clone();
    let mut merged_amount = request.amount;
    let mut merged_mode = request.mode;
    let mut merged_repo_id = request.payment_repository_id.clone();

    if let Some(existing) = existing_order {
        let found = Order::query()
            .filter(Order::id.eq(existing.id.clone()))
            .lock_for_update()
            .first()
            .await
            .map_err(|error| GatewayError::new(error.to_string()))?
            .ok_or_else(|| GatewayError::new("AGI order not found"))?;

        if found.r#type != project.r#type
            || found.status != Some(OrderStatus::Pending)
            || found.value.as_deref().is_some_and(|v| !v.is_empty())
        {
            return Err(GatewayError::new(
                "AGI payment can only be created for an unpaid order without a generated QRIS",
            ));
        }

        merged_merchant_order_id = found.merchant_order_id();
        merged_amount = found.amount.to_f64().unwrap_or(0.0);
        merged_mode = found.mode;
        if merged_repo_id.is_none() {
            merged_repo_id = found.payment_repository_id.clone();
        }
        locked_existing = Some(found);
    }

    // Messages follow Laravel's validator, as the PHP service reports them.
    let merchant_order_id = merged_merchant_order_id.trim();
    if merchant_order_id.is_empty() {
        return Err(GatewayError::new("The merchant order id field is required."));
    }
    if merchant_order_id.len() > 100 {
        return Err(GatewayError::new("The merchant order id field must not be greater than 100 characters."));
    }
    if merged_amount < 0.01 {
        return Err(GatewayError::new("The payment amount field must be at least 0.01."));
    }
    if merged_amount > 9_999_999_999_999.99 {
        return Err(GatewayError::new("The payment amount field must not be greater than 9999999999999.99."));
    }
    let payment_method = request.payment_method.clone().unwrap_or_default();
    if payment_method.is_empty() {
        return Err(GatewayError::new("The payment method field is required."));
    }

    if !matches!(payment_method.to_lowercase().as_str(), "qris" | "agi_qris") {
        return Err(GatewayError::new(
            "AGI only supports QRIS with the supplied documentation",
        ));
    }

    // `expiryPeriod` is an optional integer between 1 and 1440 minutes.
    if let Some(expiry) = request.expiry_period
        && !(1..=1440).contains(&expiry)
    {
        return Err(GatewayError::new("The expiry period field must be between 1 and 1440."));
    }

    // Version 2 needs a hosted checkout URL, and the PHP service checks it
    // before it loads the repository.
    if request.version.as_deref() == Some("2") {
        let payment_url = laravel::config()
            .section::<crate::config::services::Services>()
            .payment_url
            .clone()
            .unwrap_or_default();
        if payment_url.is_empty() {
            return Err(GatewayError::new("PAYMENT_URL is required for AGI checkout version 2"));
        }
    }

    let repository = PaymentRepositoryService::resolve(
        "bank_agi",
        Some(merged_mode),
        merged_repo_id.as_deref(),
    )
    .await?
    .ok_or_else(|| GatewayError::new("AGI Payment Repository Not Found"))?;

    let reference = locked_existing
        .as_ref()
        .map(|existing| existing.reference.clone())
        .unwrap_or_else(|| request.reference(project));
    let validity = request.expiry_period.unwrap_or(
        repository
            .credential_str("validity_period")
            .and_then(|value| value.parse().ok())
            .unwrap_or(60),
    );
    if !(1..=1440).contains(&validity) {
        return Err(GatewayError::new("The expiry period field must be between 1 and 1440."));
    }

    let amount_value = serde_json::json!(merged_amount);
    let amount = format_amount(&amount_value);

    let mut body = serde_json::json!({
        "partnerReferenceNo": reference,
        "amount": {"value": amount, "currency": "IDR"},
        "merchantId": required(&repository, "merchant_id")?,
        "validityPeriod": validity.to_string(),
        "additionalInfo": additional_info(&repository, None)?,
        "subMerchantId": required(&repository, "merchant_id")?,
        "storeId": "",
        "terminalId": "",
        "feeAmount": {"value": "0.00", "currency": "IDR"},
    });
    for (key, field) in [
        ("sub_merchant_id", "subMerchantId"),
        ("store_id", "storeId"),
        ("terminal_id", "terminalId"),
    ] {
        if let Some(value) = repository.credential_str(key).filter(|value| !value.is_empty()) {
            body[field] = serde_json::json!(value);
        }
    }

    crate::support::LogHelper::send_log("Request Order AGI", &body, Some(project.id), "request_order_agi", "SYSTEM").await;
    let response = send_transaction(&repository, GENERATE_PATH, &body, "2001700").await?;

    let qr_content = response.get("qrContent").and_then(serde_json::Value::as_str).unwrap_or_default();
    let bill_number = response
        .pointer("/additionalInfo/billNumber")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    if qr_content.is_empty() || bill_number.is_empty() {
        return Err(GatewayError::new("AGI QRIS response is missing qrContent or billNumber"));
    }

    // The bank's expiry wins when it sends one, in Jakarta time.
    let mut expired_at: laravel::time::Timestamp =
        (laravel::now() + jiff::Span::new().minutes(validity)).into();
    if let Some(expiry_time) = response
        .pointer("/additionalInfo/expiryTime")
        .and_then(serde_json::Value::as_str)
        && let Ok(date_time) = jiff::civil::DateTime::strptime("%d-%m-%Y %H:%M:%S", expiry_time)
        && let Ok(zoned) = date_time
            .to_zoned_datetime(jiff::tz::TimeZone::get("Asia/Jakarta").unwrap_or(jiff::tz::TimeZone::UTC))
    {
        expired_at = zoned.timestamp();
    }

    let gateway_reference = response.get("referenceNo").and_then(serde_json::Value::as_str).map(str::to_owned);

    let order = if let Some(mut order) = locked_existing {
        laravel::model::update!(order {
            request: Some(body.to_string()),
            response: Some(response.to_string()),
            payment_repository_id: Some(repository.id.clone()),
            payment_method: Some(String::from("AGI_QRIS")),
            gateway_reference: gateway_reference,
            gateway_bill_number: Some(bill_number.to_owned()),
            value: Some(qr_content.to_owned()),
            url: Some(qr_content.to_owned()),
            expired_at: Some(expired_at),
        })
        .await?;
        order
    } else {
        let order_id = OrderIdGenerator::generate().await?;
        laravel::model::create!(Order {
            id: order_id,
            payment_repository_id: Some(repository.id.clone()),
            r#type: project.r#type.clone(),
            reference: reference.clone(),
            name: request.customer_name(),
            payment_method: Some(String::from("AGI_QRIS")),
            amount: request.amount_decimal(),
            expired_at: Some(expired_at),
            value: Some(qr_content.to_owned()),
            address: None,
            phone: None,
            status: Some(OrderStatus::Pending),
            mode: repository.mode,
            email: request.email.clone(),
            request: Some(body.to_string()),
            response: Some(response.to_string()),
            callback: None,
            url: Some(qr_content.to_owned()),
            return_url: request.return_url.clone().or_else(|| Some(project.callback.clone())),
            notes: None,
            gateway_reference,
            gateway_bill_number: Some(bill_number.to_owned()),
        })
        .await?
    };

    OrderService::log_history(
        &order,
        OrderStatus::Pending,
        "ORDER_CREATE_AGI",
        Some("AGI QRIS created"),
        Some(&body),
        None,
    )
    .await?;
    crate::support::LogHelper::send_log("Response Order AGI", &response, Some(project.id), "response_order_agi", "SYSTEM").await;

    let mut link = Some(qr_content.to_owned());
    if request.version.as_deref() == Some("2") {
        let payment_url = laravel::config()
            .section::<crate::config::services::Services>()
            .payment_url
            .clone()
            .unwrap_or_default();
        if payment_url.is_empty() {
            return Err(GatewayError::new("PAYMENT_URL is required for AGI checkout version 2"));
        }
        let token = RedisService::generate_payment_token(project.id, &project.value, &reference, 7200)
            .await
            .map_err(GatewayError::from)?;
        link = Some(format!("{}/detailpayment?token={token}&reference={reference}", payment_url.trim_end_matches('/')));
    }

    let result = serde_json::json!({
        "reference": reference,
        "link": link,
        "qr_string": qr_content,
        "result": response,
        "message": "Success Create Order AGI QRIS",
    });

    Ok((
        order,
        OrderCreationResult {
            message: String::from("Success Create Order AGI QRIS"),
            link,
            data: result,
        },
    ))
}

/// Sign and send one AGI business call, as `sendTransaction`.
async fn send_transaction(
    repository: &crate::models::PaymentRepository,
    path: &str,
    body: &serde_json::Value,
    success_code: &str,
) -> Result<serde_json::Value, GatewayError> {
    let base_url = base_url(repository)?;
    let channel_id = required(repository, "channel_id")?;
    if !(channel_id.len() == 5 && channel_id.chars().all(|character| character.is_ascii_digit())) {
        return Err(GatewayError::new("AGI channel_id must contain exactly five digits"));
    }

    let token = b2b_token(repository).await?;
    let timestamp = laravel::now().strftime("%Y-%m-%dT%H:%M:%S%:z").to_string();
    let secret = required(repository, "bank_client_secret")?;
    let body_text = body.to_string();
    let signature = crate::support::signature::bank_agi_symmetric(
        &secret,
        "POST",
        path,
        &token,
        &body_text,
        &timestamp,
    )
    .map_err(|error| GatewayError::new(error.to_string()))?;

    let external_id = {
        use rand::RngExt as _;
        let mut rng = rand::rng();
        format!(
            "{}{:018}",
            jiff::Timestamp::now().strftime("%Y%m%d%H%M%S"),
            rng.random_range(0..1_000_000_000_000_000_000_u64)
        )
    };

    let url = format!("{base_url}{path}");
    let partner_id = required(repository, "bank_client_id")?;
    crate::support::LogHelper::send_log(
        "Request Bank AGI",
        &serde_json::json!({
            "url": url,
            "path": path,
            "header": {
                "Content-Type": "application/json",
                "Authorization": format!("Bearer {token}"),
                "X-TIMESTAMP": timestamp,
                "X-PARTNER-ID": partner_id,
                "X-EXTERNAL-ID": external_id,
                "CHANNEL-ID": channel_id,
                "X-SIGNATURE": signature,
            },
            "body": body,
        }),
        None,
        "request_bank_agi",
        "SYSTEM",
    )
    .await;

    let response = laravel::http::client::post(&url)
        .header("Content-Type", "application/json")
        .header("Authorization", format!("Bearer {token}"))
        .header("X-TIMESTAMP", &timestamp)
        .header("X-PARTNER-ID", &partner_id)
        .header("X-EXTERNAL-ID", &external_id)
        .header("CHANNEL-ID", &channel_id)
        .header("X-SIGNATURE", &signature)
        .json(body)
        .send()
        .await
        .map_err(|error| GatewayError::new(format!("AGI request failed: {error}")))?;

    let raw_response = response.text().to_string();
    let response_bytes = raw_response.len();
    let decoded: serde_json::Value = serde_json::from_str(&raw_response)
        .map_err(|_| GatewayError::new("AGI returned an invalid response"))?;

    crate::support::LogHelper::send_log(
        "Response Bank AGI",
        &serde_json::json!({
            "url": url,
            "path": path,
            "body": decoded,
            "response_bytes": response_bytes,
        }),
        None,
        "response_bank_agi",
        "SYSTEM",
    )
    .await;

    let code = decoded
        .get("responseCode")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    if code != success_code {
        let message = decoded
            .get("responseMessage")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("AGI rejected the request");

        return Err(GatewayError::new(message.to_owned()));
    }

    Ok(decoded)
}

/// `BankAgiService::checkStatus`: query a QRIS bill, optionally with a bogus
/// bill number to exercise the bank's "not found" answer.
pub async fn check_status(
    order: &crate::models::Order,
    invalid_bill_number: bool,
) -> Result<serde_json::Value, GatewayError> {
    let repository = crate::services::PaymentRepositoryService::resolve(
        "bank_agi",
        Some(order.mode),
        order.payment_repository_id.as_deref(),
    )
    .await?
    .ok_or_else(|| GatewayError::new("Bank AGI repository not found"))?;

    let bill_number = order
        .gateway_bill_number
        .clone()
        .filter(|bill| !bill.is_empty())
        .ok_or_else(|| GatewayError::new("AGI QRIS bill number is missing from the order"))?;

    let merchant_id = required(&repository, "merchant_id")?;
    let bill = if invalid_bill_number {
        use rand::RngExt as _;
        let mut rng = rand::rng();
        let bytes: Vec<u8> = (0..12).map(|_| rng.random::<u8>()).collect();
        format!("UAT-{}", hex::encode_upper(bytes))
    } else {
        bill_number
    };

    let mut info = additional_info(&repository, device_id_from_order(order))?;
    if let Some(map) = info.as_object_mut() {
        map.insert("billNumber".into(), serde_json::json!(bill));
    }

    let body = serde_json::json!({
        "originalReferenceNo": order.gateway_reference.clone().unwrap_or_else(|| order.reference.clone()),
        "originalPartnerReferenceNo": order.reference,
        "serviceCode": "18",
        "merchantId": merchant_id,
        "subMerchantId": merchant_id,
        "additionalInfo": info,
    });

    send_transaction(&repository, QUERY_PATH, &body, "2001800").await
}

/// `BankAgiService::probeBank`: send a deliberately broken QRIS request so an
/// operator can see how the bank answers each failure.
pub async fn probe_bank(
    repository: &crate::models::PaymentRepository,
    case_name: &str,
) -> Result<serde_json::Value, GatewayError> {
    let base_url = base_url(repository)?;
    let channel_id = required(repository, "channel_id")?;
    let bank_client_id = required(repository, "bank_client_id")?;
    let secret = required(repository, "bank_client_secret")?;
    let merchant_id = required(repository, "merchant_id")?;

    let merchant = if case_name == "invalid_merchant" {
        String::from("ID0000000000000")
    } else {
        merchant_id.clone()
    };

    let mut body = serde_json::json!({
        "partnerReferenceNo": format!("AGI-UAT-{}", {
            use rand::RngExt as _;
            let mut rng = rand::rng();
            let bytes: Vec<u8> = (0..6).map(|_| rng.random::<u8>()).collect();
            hex::encode_upper(bytes)
        }),
        "amount": {"value": "10000.00", "currency": "IDR"},
        "merchantId": merchant,
        "validityPeriod": "60",
        "additionalInfo": additional_info(repository, None).unwrap_or(serde_json::Value::Null),
        "subMerchantId": merchant,
        "storeId": "",
        "terminalId": "",
        "feeAmount": {"value": "0.00", "currency": "IDR"},
    });

    let token = if case_name == "invalid_token" {
        String::from("UAT-INVALID-TOKEN")
    } else {
        b2b_token(repository).await?
    };

    match case_name {
        "invalid_token" | "unauthorized_signature" | "invalid_merchant" => {}
        "missing_mandatory" => {
            body["merchantId"] = serde_json::json!("");
        }
        "invalid_format" => {
            body["amount"] = serde_json::json!({"value": "1000,abc", "currency": "IDR"});
        }
        "duplicate_external_id" => {
            body["partnerReferenceNo"] = serde_json::json!("AGI-UAT-DUPLICATE-EXTID");
        }
        other => return Err(GatewayError::new(format!("Unknown AGI probe case: {other}"))),
    }

    let timestamp = laravel::now().strftime("%Y-%m-%dT%H:%M:%S%:z").to_string();
    let raw_body = body.to_string();
    let signed_body = if case_name == "unauthorized_signature" {
        format!("{raw_body}tampered")
    } else {
        raw_body.clone()
    };
    let signature = crate::support::signature::bank_agi_symmetric(
        &secret,
        "POST",
        GENERATE_PATH,
        &token,
        &signed_body,
        &timestamp,
    )
    .map_err(|error| GatewayError::new(error.to_string()))?;

    let external_id = if case_name == "duplicate_external_id" {
        String::from("20261022000000000001")
    } else {
        use rand::RngExt as _;
        let mut rng = rand::rng();
        format!(
            "{}{:018}",
            jiff::Timestamp::now().strftime("%Y%m%d%H%M%S"),
            rng.random_range(0..1_000_000_000_000_000_000_u64)
        )
    };

    let headers = serde_json::json!({
        "Content-Type": "application/json",
        "Authorization": format!("Bearer {token}"),
        "X-TIMESTAMP": timestamp,
        "X-PARTNER-ID": bank_client_id,
        "X-EXTERNAL-ID": external_id,
        "CHANNEL-ID": channel_id,
        "X-SIGNATURE": signature,
    });

    let url = format!("{base_url}{GENERATE_PATH}");
    crate::support::LogHelper::send_log(
        "UAT Probe Bank AGI",
        &serde_json::json!({
            "case": case_name,
            "url": url,
            "header": headers,
            "body": body,
        }),
        None,
        "uat_probe_bank_agi",
        "SYSTEM",
    )
    .await;

    let response = laravel::http::client::post(&url)
        .header("Content-Type", "application/json")
        .header("Authorization", format!("Bearer {token}"))
        .header("X-TIMESTAMP", &timestamp)
        .header("X-PARTNER-ID", &bank_client_id)
        .header("X-EXTERNAL-ID", external_id)
        .header("CHANNEL-ID", channel_id)
        .header("X-SIGNATURE", signature)
        .body(raw_body.clone(), "application/json")
        .send()
        .await
        .map_err(|error| GatewayError::new(format!("AGI request failed: {error}")))?;

    let raw_response = response.text().to_string();
    let decoded: Option<serde_json::Value> = serde_json::from_str(&raw_response).ok();

    crate::support::LogHelper::send_log(
        "UAT Probe Bank AGI Response",
        &serde_json::json!({
            "case": case_name,
            "body": decoded.clone().unwrap_or_else(|| serde_json::json!("[non-JSON response omitted]")),
        }),
        None,
        "uat_probe_bank_agi_response",
        "SYSTEM",
    )
    .await;

    Ok(serde_json::json!({
        "case": case_name,
        "url": url,
        "request_headers": headers,
        "request_body": body,
        "bank_response": decoded,
        "raw_response": if decoded.is_some() { serde_json::Value::Null } else { serde_json::Value::String(raw_response) },
        "response_code": decoded.as_ref().and_then(|value| value.get("responseCode").cloned()),
        "response_message": decoded.as_ref().and_then(|value| value.get("responseMessage").cloned()),
    }))
}
