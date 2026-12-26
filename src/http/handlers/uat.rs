//! UAT (user acceptance testing) endpoints for Bank AGI (`UatTestController`).
//!
//! These are operator tools: they list test repositories, generate a QRIS,
//! query its status, replay a QRIS notification, list the test orders, and
//! probe the bank with deliberately broken requests.

use laravel::http::{Request, Response};
use laravel::prelude::*;
use serde_json::json;

use crate::enums::{PaymentModeType, ProjectSlug};
use crate::exceptions::GatewayError;
use crate::models::request::uat::{
    GenerateQrRequest, NotifyQrisRequest, ProbeBankRequest, QueryStatusRequest,
};
use crate::models::{Order, PaymentRepository, Project};
use crate::repositories::system::project_repository::ProjectRepository;
use crate::services::payment::gateway::{self, bank_agi};
use crate::services::payment::payment_repository_service::PaymentRepositoryService;
use crate::support::ApiResponse;

/// `GET /api/uat/gateways/{gateway}/repositories`
pub async fn repositories(Params(gateway): Params<String>, request: Request) -> Response {
    if gateway != ProjectSlug::BankAgi.as_str() {
        return failed_with_code("Unsupported UAT gateway", 404);
    }

    let mode = query(&request, "mode");
    let allowed = match request.user::<crate::models::User>().await {
        Ok(user) => crate::services::AccessService::allowed_repository_ids(user.as_ref()).await,
        Err(_) => Ok(None),
    };
    let allowed = match allowed {
        Ok(allowed) => allowed,
        Err(error) => return failed(&error.to_string()),
    };

    let mut query = PaymentRepository::query().filter(PaymentRepository::deleted_at.is_null());
    if let Some(allowed) = allowed {
        query = query.filter(PaymentRepository::id.is_in(allowed));
    }
    if let Some(mode) = mode.as_deref()
        && let Some(mode) = PaymentModeType::from_name(Some(mode))
    {
        query = query.filter(PaymentRepository::mode.eq(mode));
    }

    let rows = match query
        .order_by(PaymentRepository::created_at.desc())
        .limit(100)
        .get()
        .await
    {
        Ok(rows) => rows,
        Err(error) => return failed(&error.to_string()),
    };

    let mut out = Vec::new();
    for repository in rows {
        let gateway = crate::models::PaymentGateway::find(repository.payment_gateway_id.clone())
            .await
            .ok()
            .flatten();
        if gateway.as_ref().map(|gateway| gateway.key.as_str())
            != Some(ProjectSlug::BankAgi.as_str())
        {
            continue;
        }

        out.push(json!({
            "id": repository.id,
            "key": repository.key,
            "mode": repository.mode.as_str(),
            "gateway_name": gateway.map(|gateway| gateway.name),
            "updated_at": repository.updated_at.map(crate::support::FormatHelper::format_timestamp),
        }));
    }

    ApiResponse::success(json!(out), "Success", 200).into_response()
}

/// `POST /api/uat/bank-agi/generate-qr`
pub async fn generate_qr(request: Request) -> Response {
    let payload: serde_json::Value = request.json().unwrap_or(serde_json::Value::Null);
    let Ok(input) = serde_json::from_value::<GenerateQrRequest>(payload.clone()) else {
        return validation_failed();
    };

    let amount = input
        .amount
        .as_f64()
        .or_else(|| input.amount.as_str().and_then(|text| text.parse().ok()));
    let Some(amount) = amount.filter(|amount| (0.01..=9_999_999_999_999.99).contains(amount))
    else {
        return validation_failed();
    };
    if uuid::Uuid::parse_str(&input.repository_id).is_err() {
        return validation_failed();
    }
    let expiry = input.expiry_period.unwrap_or(60);
    if !(1..=1440).contains(&expiry) {
        return validation_failed();
    }

    let repository = match require_repository(&request, &input.repository_id).await {
        Ok(repository) => repository,
        Err(error) => return failed(&error),
    };
    let project = match uat_project().await {
        Ok(project) => project,
        Err(error) => return failed(&error),
    };

    let merchant_order_id = format!(
        "UAT-{}",
        crate::support::FormatHelper::random_string(12).to_uppercase()
    );
    let simulated = json!({
        "paymentRepositoryId": repository.id,
        "merchantOrderId": merchant_order_id,
        "paymentAmount": amount,
        "paymentMethod": "qris",
        "mode": repository.mode.as_str(),
        "expiryPeriod": expiry,
        "firstName": "UAT",
        "lastName": "Tester",
        "email": "uat-tester@example.com",
        "version": "1",
    });

    // The PHP controller wraps the order creation in a DB transaction.
    let connection = match laravel::db::default_connection() {
        Ok(connection) => connection,
        Err(error) => return failed(&error.to_string()),
    };
    let mut failure: Option<GatewayError> = None;
    let created = connection
        .transaction(async |_connection| {
            gateway::create_order(ProjectSlug::BankAgi, &project, &simulated)
                .await
                .map_err(|error| {
                    let message = error.message.clone();
                    failure = Some(error);
                    laravel::Error::msg(message)
                })
        })
        .await;

    match created {
        Ok((order, result)) => {
            let stored: serde_json::Value = order
                .response
                .as_deref()
                .and_then(|raw| serde_json::from_str(raw).ok())
                .unwrap_or(serde_json::Value::Null);

            ApiResponse::success(
                json!({
                    "reference": order.reference,
                    "bill_number": order.gateway_bill_number,
                    "qr_string": order.value,
                    "link": result.link,
                    "message": result.message,
                    "result": stored,
                }),
                "Success",
                200,
            )
            .into_response()
        }
        Err(error) => {
            let error = failure.unwrap_or_else(|| GatewayError::new(error.to_string()));
            failed(&error.message)
        }
    }
}

/// `POST /api/uat/bank-agi/query-status`
pub async fn query_status(request: Request) -> Response {
    let payload: serde_json::Value = request.json().unwrap_or(serde_json::Value::Null);
    let Ok(input) = serde_json::from_value::<QueryStatusRequest>(payload) else {
        return validation_failed();
    };

    let Some(order) = uat_order(&input.reference).await else {
        return failed("UAT order not found");
    };
    let Some(repository_id) = order.payment_repository_id.clone() else {
        return failed("Bank AGI repository not found");
    };
    if let Err(error) = require_repository(&request, &repository_id).await {
        return failed(&error);
    }

    match bank_agi::check_status(&order, input.invalid_bill_number.unwrap_or(false)).await {
        Ok(bank_status) => ApiResponse::success(
            json!({
                "reference": order.reference,
                "bill_number": order.gateway_bill_number,
                "amount": order.amount.to_f64().unwrap_or(0.0),
                "local_status": order.status.map(|status| status.as_str()),
                "expired_at": order.expired_at.map(crate::support::FormatHelper::format_timestamp),
                "bank_status": bank_status,
            }),
            "Success",
            200,
        )
        .into_response(),
        Err(error) => failed(&error.message),
    }
}

/// `POST /api/uat/bank-agi/notify`
///
/// Replays the bank's QRIS notification with a chosen status, by calling the
/// same processing path as the real callback.
pub async fn notify_qris(request: Request) -> Response {
    let payload: serde_json::Value = request.json().unwrap_or(serde_json::Value::Null);
    let Ok(input) = serde_json::from_value::<NotifyQrisRequest>(payload) else {
        return validation_failed();
    };
    if !matches!(
        input.latest_transaction_status.as_str(),
        "00" | "01" | "02" | "03" | "04" | "05" | "06" | "07"
    ) {
        return validation_failed();
    }

    let Some(order) = uat_order(&input.reference).await else {
        return failed("UAT order not found");
    };
    let Some(repository_id) = order.payment_repository_id.clone() else {
        return failed("Bank AGI repository not found");
    };
    let repository = match require_repository(&request, &repository_id).await {
        Ok(repository) => repository,
        Err(error) => return failed(&error),
    };

    let amount = match input.amount {
        Some(amount) => format_amount(&amount),
        None => format_amount(&json!(order.amount.to_f64().unwrap_or(0.0))),
    };
    let succeeded = input.latest_transaction_status == "00";

    let notify = json!({
        "originalReferenceNo": order.gateway_reference.clone().unwrap_or_else(|| order.reference.clone()),
        "latestTransactionStatus": input.latest_transaction_status,
        "transactionStatusDesc": if succeeded { "SUCCEED" } else { "FAILED" },
        "destinationAccountName": "UAT TESTER",
        "issuerName": "Bank Artha Graha",
        "amount": {"value": amount, "currency": "IDR"},
        "additionalInfo": {
            "merchantId": repository.credential_str("merchant_id").unwrap_or_default(),
            "merchantUser": repository.credential_str("merchant_user").unwrap_or_default(),
            "billNumber": order.gateway_bill_number.clone().unwrap_or_default(),
        },
    });

    // Reuse the real callback processor by building the request it expects.
    let body = notify.to_string();
    let timestamp = laravel::now()
        .strftime("%Y-%m-%dT%H:%M:%S%.3f%:z")
        .to_string();
    let external_id = crate::support::FormatHelper::random_string(32);
    let channel_id = repository
        .credential_str("channel_id")
        .unwrap_or("BAG-API")
        .to_owned();
    let partner_id = repository
        .credential_str("client_key")
        .unwrap_or("UAT")
        .to_owned();
    let secret = repository
        .credential_str("bank_client_secret")
        .unwrap_or_default()
        .to_owned();

    let signature = match crate::support::signature::bank_agi_symmetric(
        &secret,
        "POST",
        "/api/bank/agi/notify-qris",
        "",
        &body,
        &timestamp,
    ) {
        Ok(signature) => signature,
        Err(error) => return failed(&error.to_string()),
    };

    // A notifier request as the bank would send it.
    let http_request = http::Request::builder()
        .method(http::Method::POST)
        .uri("/api/bank/agi/notify-qris")
        .header("Content-Type", "application/json")
        .header("Accept", "application/json")
        .header("X-PARTNER-ID", partner_id)
        .header("X-TIMESTAMP", &timestamp)
        .header("X-EXTERNAL-ID", external_id)
        .header("CHANNEL-ID", channel_id)
        .header("X-SIGNATURE", signature)
        .body(laravel::axum::body::Body::from(body));
    // The bank's request carries no client address in this replay.
    let rebuilt = match http_request {
        Ok(http_request) => Request::from_http(http_request),
        Err(error) => return failed(&error.to_string()),
    };

    // The PHP controller wraps the callback (and the order writes) in a DB
    // transaction, so a failure rolls the order back.
    let connection = match laravel::db::default_connection() {
        Ok(connection) => connection,
        Err(error) => return failed(&error.to_string()),
    };
    let mut failure: Option<crate::http::handlers::bank_agi::AgiError> = None;
    let handled = connection
        .transaction(async |_connection| {
            crate::http::handlers::bank_agi::process_qris_callback(&rebuilt)
                .await
                .map_err(|error| {
                    let message = error.message.clone();
                    failure = Some(error);
                    laravel::Error::msg(message)
                })
        })
        .await;

    match handled {
        Ok(response) => {
            let reloaded = Order::find(order.id).await.ok().flatten();

            ApiResponse::success(
                json!({
                    "notify_response": response,
                    "local_status": reloaded.and_then(|order| order.status).map(|status| status.as_str()),
                }),
                "Success",
                200,
            )
            .into_response()
        }
        Err(error) => {
            let error = failure.unwrap_or_else(|| crate::http::handlers::bank_agi::AgiError {
                response_code: String::from("5001901"),
                message: error.to_string(),
                http_status: 500,
            });
            failed(&error.message)
        }
    }
}

/// `GET /api/uat/orders`
pub async fn list_orders(request: Request) -> Response {
    let per_page = crate::support::PaginationHelper::per_page(
        query(&request, "per_page")
            .or_else(|| query(&request, "perPage"))
            .as_deref(),
        20,
        crate::support::pagination_helper::MAX_PER_PAGE,
    );

    match Order::query()
        .filter(Order::r#type.eq("TEST"))
        .order_by(Order::created_at.desc())
        .limit(per_page)
        .get()
        .await
    {
        Ok(rows) => ApiResponse::success(
            json!(
                rows.into_iter()
                    .map(|order| json!({
                        "reference": order.reference,
                        "bill_number": order.gateway_bill_number,
                        "amount": order.amount.to_f64().unwrap_or(0.0),
                        "status": order.status.map(|status| status.as_str()),
                        "mode": order.mode.as_str(),
                        "created_at": order.created_at.map(crate::support::FormatHelper::format_timestamp),
                    }))
                    .collect::<Vec<_>>()
            ),
            "Success",
            200,
        )
        .into_response(),
        Err(error) => failed(&error.to_string()),
    }
}

/// `POST /api/uat/bank-agi/probe`
pub async fn probe_bank(request: Request) -> Response {
    let payload: serde_json::Value = request.json().unwrap_or(serde_json::Value::Null);
    let Ok(input) = serde_json::from_value::<ProbeBankRequest>(payload) else {
        return validation_failed();
    };

    const CASES: [&str; 6] = [
        "invalid_token",
        "unauthorized_signature",
        "missing_mandatory",
        "invalid_format",
        "duplicate_external_id",
        "invalid_merchant",
    ];
    if !CASES.contains(&input.case_name.as_str()) {
        return validation_failed();
    }

    let repository = match require_repository(&request, &input.repository_id).await {
        Ok(repository) => repository,
        Err(error) => return failed(&error),
    };

    match bank_agi::probe_bank(&repository, &input.case_name).await {
        Ok(result) => ApiResponse::success(result, "Success", 200).into_response(),
        Err(error) => failed(&error.message),
    }
}

/// Load a repository and require it to be a Bank AGI one the user may see.
async fn require_repository(request: &Request, id: &str) -> Result<PaymentRepository, String> {
    let repository = PaymentRepositoryService::by_id(id)
        .await
        .map_err(|error| error.to_string())?
        .ok_or_else(|| String::from("Bank AGI repository not found"))?;

    let gateway = crate::models::PaymentGateway::find(repository.payment_gateway_id.clone())
        .await
        .ok()
        .flatten();
    if gateway.as_ref().map(|gateway| gateway.key.as_str()) != Some(ProjectSlug::BankAgi.as_str()) {
        return Err(String::from("Bank AGI repository not found"));
    }

    let allowed = match request.user::<crate::models::User>().await {
        Ok(user) => {
            crate::services::AccessService::can_access_repository(user.as_ref(), &repository.id)
                .await
        }
        Err(_) => Ok(false),
    };
    if !allowed.unwrap_or(false) {
        return Err(String::from("Bank AGI repository not found"));
    }

    Ok(repository)
}

/// The shared `TEST` project that UAT orders belong to.
async fn uat_project() -> Result<Project, String> {
    // The shared test project is reused, but its gateway is always Bank AGI
    // for UAT: the PHP controller sets the slug after `firstOrCreate`.
    if let Some(mut project) = Project::query()
        .filter(Project::r#type.eq("TEST"))
        .first()
        .await
        .map_err(|error| error.to_string())?
    {
        if project.slug != ProjectSlug::BankAgi.as_str() {
            project
                .update()
                .slug(ProjectSlug::BankAgi.as_str())
                .await
                .map_err(|error| error.to_string())?;
        }

        return Ok(project);
    }

    let app_url = laravel::config().app.url.clone();
    let (key, secure, value) = ProjectRepository::generate_credentials();
    Project::query()
        .create()
        .name("System Test Project")
        .r#type("TEST")
        .slug(ProjectSlug::BankAgi.as_str())
        .key(key)
        .secure(secure)
        .callback(format!(
            "{app_url}/api/callback/{}",
            ProjectSlug::BankAgi.as_str()
        ))
        .value(value)
        .await
        .map_err(|error| error.to_string())
}

/// The latest `TEST` order with this reference.
async fn uat_order(reference: &str) -> Option<Order> {
    Order::query()
        .filter(Order::reference.eq(reference))
        .filter(Order::r#type.eq("TEST"))
        .order_by(Order::created_at.desc())
        .first()
        .await
        .ok()
        .flatten()
}

/// Amount as `100.50`: two decimals, no leading zeros.
pub fn format_amount(amount: &serde_json::Value) -> String {
    let text = match amount {
        serde_json::Value::String(text) => text.clone(),
        other => other.to_string(),
    };
    let text = text.trim_start_matches('+');
    let (whole, fraction) = text.split_once('.').unwrap_or((text, ""));

    // No leading zeros, and the fraction padded to two digits.
    let whole = whole.trim_start_matches('0');
    let whole = if whole.is_empty() { "0" } else { whole };

    format!("{whole}.{}", format!("{fraction:<2}").replace(' ', "0"))
}

fn query(request: &Request, name: &str) -> Option<String> {
    let query = request.uri().query()?;

    url::form_urlencoded::parse(query.as_bytes())
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.into_owned())
}

fn failed(message: &str) -> Response {
    tracing::error!(code = 400, message, "UAT API request failed");
    ApiResponse::failed_simple(json!(message), message, 400).into_response()
}

fn failed_with_code(message: &str, code: u16) -> Response {
    if code == 400 || code >= 500 {
        tracing::error!(code, message, "UAT API request failed");
    }
    ApiResponse::failed_simple(json!(message), message, code).into_response()
}

fn validation_failed() -> Response {
    ApiResponse::failed_simple(
        json!("The given data was invalid."),
        "The given data was invalid.",
        422,
    )
    .into_response()
}
