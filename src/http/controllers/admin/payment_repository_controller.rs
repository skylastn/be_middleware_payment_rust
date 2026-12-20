//! Payment repositories in the backoffice (`PaymentController` repository actions).

use crate::models::request::payment::CreatePaymentRepositoryRequest;
use laravel::http::{Request, Response};
use laravel::prelude::*;

use crate::enums::PaymentModeType;
use crate::http::controllers::admin::helpers::{
    failed, not_found, page, per_page, query, validation_failed,
};
use crate::models::response::payment::repository_payload;
use crate::models::{PaymentGateway, PaymentRepository};
use crate::repositories::system::project_repository::ProjectRepository;
use crate::support::ApiResponse;

pub async fn list_repositories(request: Request) -> Response {
    use crate::services::AccessService;

    let per_page = per_page(&request, 10);
    let page = page(&request);
    let search = query(&request, "search");
    let mode = query(&request, "mode");

    let admin = request
        .user::<crate::models::User>()
        .await
        .ok()
        .flatten()
        .is_some_and(|user| user.is_admin());
    let allowed = match request.user::<crate::models::User>().await {
        Ok(user) => AccessService::allowed_repository_ids(user.as_ref()).await,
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
    if let Some(search) = search.as_deref().filter(|search| !search.is_empty()) {
        let pattern = format!("%{search}%");
        query = query.filter(
            PaymentRepository::id.like(&pattern)
                | PaymentRepository::payment_gateway_id.like(&pattern)
                | laravel::db::col("value").like(&pattern),
        );
    }
    if let Some(mode) = mode
        .as_deref()
        .filter(|mode| !mode.is_empty() && *mode != "all")
        && let Some(mode) = PaymentModeType::from_name(Some(mode))
    {
        query = query.filter(PaymentRepository::mode.eq(mode));
    }

    match (
        query.clone().count().await,
        query
            .order_by(PaymentRepository::id.desc())
            .offset((page - 1) * per_page)
            .limit(per_page)
            .get()
            .await,
    ) {
        (Ok(total), Ok(rows)) => {
            let mut items = Vec::with_capacity(rows.len());
            for row in rows {
                items.push(repository_payload(row, admin).await);
            }

            ApiResponse::pagination(total, per_page, page, serde_json::json!(items)).into_response()
        }
        (Err(error), _) | (_, Err(error)) => failed(&error.to_string()),
    }
}

pub async fn show_repository(Params(id): Params<String>, request: Request) -> Response {
    let admin = request
        .user::<crate::models::User>()
        .await
        .ok()
        .flatten()
        .is_some_and(|user| user.is_admin());

    let Some(repository) = PaymentRepository::find(id.clone()).await.ok().flatten() else {
        return not_found("Payment Repository Not Found");
    };

    let allowed = match request.user::<crate::models::User>().await {
        Ok(user) => crate::services::AccessService::can_access_repository(user.as_ref(), &id).await,
        Err(_) => Ok(false),
    };
    if !allowed.unwrap_or(false) {
        return not_found("Payment Repository Not Found");
    }

    ApiResponse::success(
        serde_json::json!(repository_payload(repository, admin).await),
        "Success",
        200,
    )
    .into_response()
}

pub async fn create_repository(request: Request) -> Response {
    let Ok(input) = request.validate::<CreatePaymentRepositoryRequest>().await else {
        return validation_failed();
    };

    let (Some(gateway_id), Some(mode)) = (input.payment_gateway_id.clone(), input.mode.as_deref())
    else {
        return validation_failed();
    };
    let Some(mode) = PaymentModeType::from_name(Some(mode)) else {
        return validation_failed();
    };

    let result = PaymentRepository::query()
        .create()
        .payment_gateway_id(gateway_id)
        .key(input.key)
        .mode(mode)
        .value(input.value)
        .await;

    match result {
        Ok(repository) => {
            let payload = repository_payload(repository, true).await;
            ApiResponse::success(
                serde_json::json!(payload),
                "Success Create Payment Repository",
                201,
            )
            .into_response()
        }
        Err(error) => failed(&error.to_string()),
    }
}

pub async fn update_repository(Params(id): Params<String>, request: Request) -> Response {
    let Ok(input) = request.validate::<CreatePaymentRepositoryRequest>().await else {
        return validation_failed();
    };

    let Some(repository) = PaymentRepository::find(id.clone()).await.ok().flatten() else {
        return not_found("Payment Repository Not Found");
    };

    let mode = match input
        .mode
        .as_deref()
        .map(|mode| PaymentModeType::from_name(Some(mode)))
    {
        Some(Some(mode)) => Some(mode),
        Some(None) => return validation_failed(),
        None => None,
    };

    let admin = request
        .user::<crate::models::User>()
        .await
        .ok()
        .flatten()
        .is_some_and(|user| user.is_admin());
    let mut repository = repository;
    let mut update = repository.update();
    if let Some(gateway_id) = input.payment_gateway_id.as_deref() {
        update = update.payment_gateway_id(gateway_id);
    }
    if let Some(key) = input.key.as_deref() {
        update = update.key(key);
    }
    if let Some(mode) = mode {
        update = update.mode(mode);
    }
    update = update.value(input.value);
    let result = update.await;

    match result {
        Ok(()) => {
            let reloaded = PaymentRepository::find(id)
                .await
                .ok()
                .flatten()
                .unwrap_or(repository);
            ApiResponse::success(
                serde_json::json!(repository_payload(reloaded, admin).await),
                "Success",
                200,
            )
            .into_response()
        }
        Err(error) => failed(&error.to_string()),
    }
}

pub async fn delete_repository(Params(id): Params<String>) -> Response {
    let Some(repository) = PaymentRepository::find(id).await.ok().flatten() else {
        return not_found("Payment Repository Not Found");
    };

    // A soft delete, as the model uses SoftDeletes.
    let mut repository = repository;
    let result = repository.update().deleted_at(Some(laravel::now())).await;

    match result {
        Ok(()) => ApiResponse::success(
            serde_json::json!(null),
            "Success Delete Payment Repository",
            200,
        )
        .into_response(),
        Err(error) => failed(&error.to_string()),
    }
}

pub async fn test_order(Params(id): Params<String>, request: Request) -> Response {
    let Some(repository) = PaymentRepository::find(id.clone()).await.ok().flatten() else {
        return not_found("Payment Repository Not Found");
    };

    let allowed = match request.user::<crate::models::User>().await {
        Ok(user) => crate::services::AccessService::can_access_repository(user.as_ref(), &id).await,
        Err(_) => Ok(false),
    };
    if !allowed.unwrap_or(false) {
        return not_found("Payment Repository Not Found");
    }

    let gateway = PaymentGateway::find(repository.payment_gateway_id.clone())
        .await
        .ok()
        .flatten();
    let gateway_key = gateway
        .as_ref()
        .map(|gateway| gateway.key.to_lowercase())
        .or_else(|| repository.key.clone().map(|key| key.to_lowercase()))
        .unwrap_or_default();
    let slug = crate::enums::ProjectSlug::try_from_name(gateway_key.trim()).or_else(|| {
        crate::enums::ProjectSlug::ALL
            .into_iter()
            .find(|slug| gateway_key.contains(slug.as_str()))
    });
    let Some(slug) = slug else {
        return failed(&format!("Unsupported payment gateway: {gateway_key}"));
    };

    let params: serde_json::Value = request.json().unwrap_or(serde_json::Value::Null);
    let amount = params
        .get("paymentAmount")
        .or_else(|| params.get("amount"))
        .and_then(|value| {
            value
                .as_f64()
                .or_else(|| value.as_str().and_then(|text| text.parse().ok()))
        })
        .unwrap_or(10_000.0);
    if amount <= 0.0 {
        return failed("Test amount must be greater than 0");
    }

    let currency = if slug == crate::enums::ProjectSlug::Stripe {
        params
            .get("currency")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("myr")
            .to_lowercase()
    } else {
        params
            .get("currency")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("IDR")
            .to_uppercase()
    };

    let payment_method = params
        .get("paymentMethod")
        .or_else(|| params.get("payment_method"))
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned)
        .filter(|method| !method.is_empty())
        .unwrap_or_else(|| {
            if matches!(
                slug,
                crate::enums::ProjectSlug::Paprika | crate::enums::ProjectSlug::BankAgi
            ) {
                String::from("qris")
            } else {
                String::new()
            }
        });

    let version = params
        .get("version")
        .and_then(serde_json::Value::as_str)
        .filter(|version| !version.is_empty())
        .unwrap_or("1");

    // A fixed test project carries the callback target.
    let app_url = laravel::config().app.url.clone();
    let project = match crate::models::Project::query()
        .filter(crate::models::Project::r#type.eq("TEST"))
        .first()
        .await
        .ok()
        .flatten()
    {
        Some(mut project) => {
            // The test project follows the gateway under test, as PHP does.
            if project.slug != slug.as_str() {
                match project.update().slug(slug.as_str()).await {
                    Ok(()) => {}
                    Err(error) => return failed(&error.to_string()),
                }
            }
            project
        }
        None => {
            let (key, secure, value) = ProjectRepository::generate_credentials();
            match crate::models::Project::query()
                .create()
                .name("System Test Project")
                .r#type("TEST")
                .slug(slug.as_str())
                .key(key)
                .secure(secure)
                .callback(format!("{}/api/callback/{}", app_url, slug.as_str()))
                .value(value)
                .await
            {
                Ok(project) => project,
                Err(error) => return failed(&error.to_string()),
            }
        }
    };

    let order_number = format!(
        "{}-{}{}",
        slug.as_str().to_uppercase(),
        jiff::Timestamp::now().as_second(),
        rand::random::<u8>() % 90 + 10
    );
    let mode = repository.mode.as_str();
    let gateway_name = gateway
        .as_ref()
        .map(|gateway| gateway.name.clone())
        .unwrap_or_else(|| slug.as_str().to_uppercase());

    let simulated = serde_json::json!({
        "paymentRepositoryId": repository.id,
        "merchantOrderId": order_number,
        "paymentAmount": amount,
        "paymentMethod": payment_method,
        "productDetails": format!("Test Order for {gateway_name} ({mode})"),
        "email": params.get("email").and_then(serde_json::Value::as_str).unwrap_or("test-buyer@example.com"),
        "firstName": params.get("name").and_then(serde_json::Value::as_str).unwrap_or("Test Buyer"),
        "lastName": "QA",
        "phone": "08123456789",
        "address": "Jakarta, Indonesia",
        "customerVaName": params.get("name").and_then(serde_json::Value::as_str).unwrap_or("Test Buyer"),
        "currency": currency,
        "mode": mode,
        "returnUrl": params
            .get("returnUrl")
            .or_else(|| params.get("return_url"))
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned)
            .unwrap_or_else(|| format!("{app_url}/admin/payment-repositories")),
        "callbackUrl": format!("{}/api/callback/{}", app_url, slug.as_str()),
        "expiryPeriod": 60,
        "version": version,
    });

    match crate::services::payment::gateway::create_order(slug, &project, &simulated).await {
        Ok((_order, result)) => {
            // The result carries the checkout target as `link`.
            let checkout_url = result.link.clone();

            ApiResponse::success(
                serde_json::json!({
                    "success": true,
                    "gateway": gateway_name,
                    "mode": mode,
                    "repository_id": repository.id,
                    "order_reference": format!("TEST-{order_number}"),
                    "amount": amount,
                    "currency": currency.to_uppercase(),
                    "version": version,
                    "checkout_url": checkout_url,
                    "raw_result": serde_json::to_value(&result).unwrap_or(serde_json::Value::Null),
                }),
                "Test order created successfully on gateway.",
                200,
            )
            .into_response()
        }
        Err(error) => failed(&error.message),
    }
}
