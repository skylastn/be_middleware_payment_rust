//! Paprika adapter (`PaprikaService::orderPaprika`).
//!
//! Two flows, chosen by the requested payment method: QRIS (`qr-mpm-generate`)
//! and virtual account (`transfer-va/create-va`). Both sign with the SNAP
//! helpers in [`super::paprika_snap`].

use crate::enums::OrderStatus;
use crate::models::{Order, Project};
use crate::services::payment::gateway::paprika_snap;
use crate::models::request::payment::OrderRequest;
use crate::models::response::gateway::OrderCreationResult;
use crate::exceptions::GatewayError;
use crate::services::{OrderService, PaymentRepositoryService, RedisService};
use crate::support::OrderIdGenerator;

/// Create an order through Paprika, as `orderPaprika` routes it.
pub async fn create_order(
    project: &Project,
    request: &OrderRequest,
) -> Result<(Order, OrderCreationResult), GatewayError> {
    let Some(payment_method) = request.payment_method.as_deref().filter(|method| !method.is_empty()) else {
        return Err(GatewayError::new("payment method is requred"));
    };

    if payment_method.to_lowercase() == "qris" {
        return create_qris(project, request).await;
    }

    let bank_codes = crate::services::PaymentDiscoveryService::bank_code_map_by_gateway_key("paprika")
        .await
        .map_err(GatewayError::from)?;
    if bank_codes.contains_key(&payment_method.to_uppercase()) {
        return create_va(project, request).await;
    }

    Err(GatewayError::new(format!(
        "no supported payment method {payment_method}"
    )))
}

/// Resolve the repository and the common order fields.
async fn prepare(
    project: &Project,
    request: &OrderRequest,
) -> Result<(crate::models::PaymentRepository, String, String, Order), GatewayError> {
    let repository = PaymentRepositoryService::resolve(
        "paprika",
        Some(request.mode),
        request.payment_repository_id.as_deref(),
    )
    .await?
    .ok_or_else(|| GatewayError::new("Payment Repository Not Found"))?;

    let base_url = repository
        .credential_str("base_url")
        .unwrap_or_default()
        .trim_end_matches('/')
        .to_owned();
    if base_url.is_empty() {
        return Err(GatewayError::new("Paprika base_url is not configured"));
    }

    let reference = request.reference(project);
    let order_id = OrderIdGenerator::generate().await?;

    let order = laravel::model::create!(Order {
        id: order_id,
        payment_repository_id: None,
        r#type: project.r#type.clone(),
        reference: reference.clone(),
        name: request.customer_name(),
        payment_method: request.payment_method.clone().unwrap_or_default(),
        amount: request.amount_decimal(),
        expired_at: None,
        value: None,
        address: None,
        phone: request.phone.clone(),
        status: Some(OrderStatus::Pending),
        mode: request.mode,
        email: request.email.clone(),
        request: None,
        response: None,
        callback: None,
        url: None,
        return_url: request.return_url.clone().or_else(|| Some(project.callback.clone())),
        notes: None,
        gateway_reference: None,
        gateway_bill_number: None,
    })
    .await?;

    Ok((repository, base_url, reference, order))
}

/// `createQris`: dynamic QRIS through `qr-mpm-generate`.
async fn create_qris(
    project: &Project,
    request: &OrderRequest,
) -> Result<(Order, OrderCreationResult), GatewayError> {
    let (repository, base_url, reference, order) = prepare(project, request).await?;

    let url = format!("{base_url}/api/snap/v1.0/qr/qr-mpm-generate");
    let body = serde_json::json!({
        "partnerReferenceNo": reference,
        "amount": {
            "value": format!("{:.2}", request.amount),
            "currency": "IDR",
        },
    });

    let access_token = paprika_snap::b2b_access_token(&repository).await?;
    let timestamp = laravel::now().strftime("%Y-%m-%dT%H:%M:%S%:z").to_string();
    let headers = paprika_snap::sign(
        &repository,
        &access_token,
        "POST",
        "/api/snap/v1.0/qr/qr-mpm-generate",
        &body.to_string(),
        &timestamp,
    )?;

    let order = set_request(order, &body).await?;

    crate::support::LogHelper::send_log(
        "Request Order Paprika",
        &serde_json::json!({
            "url": url,
            "header": {
                "Authorization": format!("Bearer {}", headers.access_token),
                "Content-Type": "application/json",
                "X-PARTNER-ID": headers.client_key,
                "X-TIMESTAMP": headers.timestamp,
                "X-SIGNATURE": headers.signature,
                "CHANNEL-ID": "95221",
            },
            "body": body,
        }),
        Some(project.id),
        "request_order_paprika",
        "SYSTEM",
    )
    .await;

    let response = send(&url, &headers, &body).await?;

    crate::support::LogHelper::send_log(
        "Response Order Paprika",
        &response,
        Some(project.id),
        "response_order_paprika",
        "SYSTEM",
    )
    .await;

    if let Err(error) = assert_paprika_success(&response) {
        crate::support::LogHelper::send_log(
            "Paprika Order Rejected",
            &serde_json::json!({
                "responseCode": response.get("responseCode"),
                "responseMessage": response.get("responseMessage"),
                "response": response,
            }),
            Some(project.id),
            "paprika_order_rejected",
            "SYSTEM",
        )
        .await;
        return Err(error);
    }

    let qr_content = response.get("qrContent").and_then(serde_json::Value::as_str).map(str::to_owned);
    let qr_url = response.get("qrUrl").and_then(serde_json::Value::as_str).map(str::to_owned);

    let link = qr_content.clone().or(qr_url.clone());
    let order = finalize(order, &response, qr_url.or(qr_content.clone()), qr_content, &repository).await?;

    let link = checkout_link(project, request, &order, link).await?;

    Ok((
        order,
        OrderCreationResult {
            message: String::from("Success Create Order Paprika"),
            link,
            data: response,
        },
    ))
}

/// `createVA`: virtual account through `transfer-va/create-va`.
async fn create_va(
    project: &Project,
    request: &OrderRequest,
) -> Result<(Order, OrderCreationResult), GatewayError> {
    let (repository, base_url, reference, order) = prepare(project, request).await?;

    let payment_method = request.payment_method.clone().unwrap_or_default();
    let bank_codes = crate::services::PaymentDiscoveryService::bank_code_map_by_gateway_key("paprika")
        .await
        .map_err(GatewayError::from)?;
    let bank_code = bank_codes
        .get(&payment_method.to_uppercase())
        .cloned()
        .unwrap_or_default();
    if bank_code.is_empty() {
        return Err(GatewayError::new(format!(
            "Unsupported VA payment method: {payment_method}"
        )));
    }

    let url = format!("{base_url}/api/snap/v1.0/transfer-va/create-va");
    let body = serde_json::json!({
        "customerNo": "",
        "virtualAccountName": request.customer_name().unwrap_or_else(|| String::from("Paprika VA")),
        "virtualAccountEmail": request.email.clone().unwrap_or_default(),
        "virtualAccountPhone": request.phone.clone().unwrap_or_default(),
        "trxId": reference,
        "totalAmount": {
            "value": format!("{:.2}", request.amount),
            "currency": request.currency.clone().unwrap_or_else(|| String::from("IDR")).to_uppercase(),
        },
        "virtualAccountTrxType": "C",
        "expiredDate": "",
        "additionalInfo": {"bankCode": bank_code},
    });

    let access_token = paprika_snap::b2b_access_token(&repository).await?;
    let timestamp = laravel::now().strftime("%Y-%m-%dT%H:%M:%S%:z").to_string();
    let headers = paprika_snap::sign(
        &repository,
        &access_token,
        "POST",
        "/api/snap/v1.0/transfer-va/create-va",
        &body.to_string(),
        &timestamp,
    )?;

    let order = set_request(order, &body).await?;

    crate::support::LogHelper::send_log(
        "Request Order Paprika VA",
        &serde_json::json!({
            "url": url,
            "header": {
                "Authorization": format!("Bearer {}", headers.access_token),
                "Content-Type": "application/json",
                "X-PARTNER-ID": headers.client_key,
                "X-TIMESTAMP": headers.timestamp,
                "X-SIGNATURE": headers.signature,
                "CHANNEL-ID": "95221",
            },
            "body": body,
        }),
        Some(project.id),
        "request_order_paprika_va",
        "SYSTEM",
    )
    .await;

    let response = send(&url, &headers, &body).await?;

    crate::support::LogHelper::send_log(
        "Response Order Paprika VA",
        &response,
        Some(project.id),
        "response_order_paprika_va",
        "SYSTEM",
    )
    .await;

    if let Err(error) = assert_paprika_success(&response) {
        crate::support::LogHelper::send_log(
            "Paprika Order Rejected",
            &serde_json::json!({
                "responseCode": response.get("responseCode"),
                "responseMessage": response.get("responseMessage"),
                "response": response,
            }),
            Some(project.id),
            "paprika_order_rejected",
            "SYSTEM",
        )
        .await;
        return Err(error);
    }

    let va_number = response
        .pointer("/virtualAccountData/virtualAccountNo")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned);

    let order = finalize(order, &response, va_number.clone(), va_number.clone(), &repository).await?;

    let link = checkout_link(project, request, &order, va_number).await?;

    Ok((
        order,
        OrderCreationResult {
            message: String::from("Success Create Order Paprika"),
            link,
            data: response,
        },
    ))
}

/// Store the signed body on the order before the gateway call, as PHP does.
async fn set_request(mut order: Order, body: &serde_json::Value) -> Result<Order, GatewayError> {
    laravel::model::update!(order {
        request: Some(body.to_string()),
        status: OrderStatus::Pending,
    })
    .await?;

    Ok(order)
}

/// Store the gateway's answer on the order.
async fn finalize(
    mut order: Order,
    response: &serde_json::Value,
    url: Option<String>,
    value: Option<String>,
    repository: &crate::models::PaymentRepository,
) -> Result<Order, GatewayError> {
    laravel::model::update!(order {
        response: Some(response.to_string()),
        url: url,
        value: value,
        payment_repository_id: Some(repository.id.clone()),
    })
    .await?;

    OrderService::log_history(
        &order,
        OrderStatus::Pending,
        "ORDER_CREATE_PAPRIKA",
        Some("Order created with status PENDING"),
        Some(response),
        None,
    )
    .await?;

    Ok(order)
}

/// With `version=2`, the client is sent to the hosted payment page instead of
/// the raw QR/VA value.
async fn checkout_link(
    project: &Project,
    request: &OrderRequest,
    order: &Order,
    fallback: Option<String>,
) -> Result<Option<String>, GatewayError> {
    if request.version.as_deref() != Some("2") {
        return Ok(fallback);
    }

    let payment_url = laravel::config()
        .section::<crate::config::services::Services>()
        .payment_url
        .clone()
        .unwrap_or_default();
    let token = RedisService::generate_payment_token(project.id, &project.value, &order.reference, 7200)
        .await
        .map_err(GatewayError::from)?;

    Ok(Some(if request.payment_method.as_deref().is_some_and(|method| !method.is_empty()) {
        format!("{payment_url}/detailpayment?token={token}&reference={}", order.reference)
    } else {
        format!("{payment_url}/home?token={token}&reference={}", order.reference)
    }))
}

/// POST the signed body with the SNAP headers.
async fn send(
    url: &str,
    headers: &paprika_snap::SnapHeaders,
    body: &serde_json::Value,
) -> Result<serde_json::Value, GatewayError> {
    let external_id = paprika_snap::daily_unique(url, 28);

    let response = laravel::http::client::post(url)
        .header("Authorization", format!("Bearer {}", headers.access_token))
        .header("Content-Type", "application/json")
        .header("X-PARTNER-ID", headers.client_key.clone())
        .header("X-TIMESTAMP", headers.timestamp.clone())
        .header("X-SIGNATURE", headers.signature.clone())
        .header("X-EXTERNAL-ID", external_id)
        .header("CHANNEL-ID", "95221")
        .json(body)
        .send()
        .await
        .map_err(|error| GatewayError::new(format!("Paprika request failed: {error}")))?;

    serde_json::from_str(&response.text())
        .map_err(|_| GatewayError::new("Paprika returned an invalid response"))
}

/// Fail when Paprika reports an unsuccessful response, as `assertPaprikaSuccess`.
pub fn assert_paprika_success(response: &serde_json::Value) -> Result<(), GatewayError> {
    let has_va = response
        .pointer("/virtualAccountData/virtualAccountNo")
        .is_some_and(|value| !value.is_null());
    if has_va {
        return Ok(());
    }

    if let Some(code) = response.get("responseCode").and_then(serde_json::Value::as_str)
        && code.starts_with("200")
    {
        return Ok(());
    }

    let message = response
        .get("responseMessage")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("Failed to create order at Paprika");

    Err(GatewayError::new(message.to_owned()))
}
