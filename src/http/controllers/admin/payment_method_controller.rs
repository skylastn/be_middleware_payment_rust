//! Payment methods in the backoffice (`PaymentController` method actions).

use laravel::http::{Request, Response};
use crate::models::request::payment::CreatePaymentMethodRequest;
use laravel::prelude::*;

use crate::http::controllers::admin::helpers::{
    failed, find_method, invalidate_caches, not_found, page, per_page, query, validation_failed,
};
use crate::models::response::payment::PaymentMethodResponse;
use crate::models::{PaymentCategory, PaymentGateway, PaymentMethod};
use crate::services::PaymentDiscoveryService;
use crate::support::ApiResponse;



/// `GET /api/admin/payment-categories`
/// `POST /api/admin/payment-categories/create`
/// `PUT /api/admin/payment-categories/{id}`
/// `DELETE /api/admin/payment-categories/{id}`
/// `GET /api/admin/payment-methods`
pub async fn list_methods(request: Request) -> Response {
    let per_page = per_page(&request, 10);
    let page = page(&request);
    let search = query(&request, "search");
    let gateway_id = query(&request, "payment_gateway_id").or_else(|| query(&request, "paymentGatewayId"));
    let gateway_key = query(&request, "payment_gateway_key")
        .or_else(|| query(&request, "paymentGatewayKey"))
        .or_else(|| query(&request, "from"));
    let categories = query(&request, "categoriesKey");
    // PHP: `$request->has('is_active') && $request->query('is_active') !== 'all'
    // ? $request->boolean('is_active') : null` — any other value is a boolean.
    let is_active = query(&request, "is_active")
        .filter(|value| value != "all")
        .map(|value| truthy_flag(value.as_str()));

    let filters = crate::models::response::discovery::MethodFilters {
        categories_key: categories
            .map(|value| value.split(',').map(|item| item.trim().to_owned()).collect())
            .unwrap_or_default(),
        payment_gateway_id: gateway_id,
        payment_gateway_key: gateway_key,
        is_active,
        search,
    };

    match PaymentDiscoveryService::list_methods(&filters).await {
        Ok(methods) => {
            // PHP paginates the *filtered* query, so `total` reflects the
            // search/gateway/active filters too.
            let total = methods.len() as u64;
            let start = ((page - 1) * per_page) as usize;
            let payload: Vec<PaymentMethodResponse> = methods
                .into_iter()
                .skip(start)
                .take(per_page as usize)
                .map(Into::into)
                .collect();

            ApiResponse::pagination(total, per_page, page, serde_json::json!(payload)).into_response()
        }
        Err(error) => failed(&error.to_string()),
    }
}

/// `POST /api/admin/payment-methods/create`
pub async fn create_method(request: Request) -> Response {
    let Ok(input) = request.validate::<CreatePaymentMethodRequest>().await else {
        return validation_failed();
    };

    let (Some(key), Some(name), Some(gateway_id)) = (input.key.clone(), input.name.clone(), input.payment_gateway_id.clone()) else {
        return validation_failed();
    };
    if let Err(error) = validate_method_references(input.category_id, &gateway_id).await {
        return error;
    }
    let image = match process_payment_method_image(input.image.as_deref()).await {
        Ok(image) => image,
        Err(message) => return failed(&message),
    };

    let result = PaymentMethod::query()
        .create()
        .key(key)
        .name(name)
        .category_id(input.category_id)
        .payment_gateway_id(gateway_id)
        .bank_code(input.bank_code.unwrap_or_default())
        .image(image)
        .is_active(input.is_active.unwrap_or(true))
        .await;

    match result {
        Ok(method) => {
            invalidate_caches().await;
            let payload = method_payload(method).await;

            ApiResponse::success(serde_json::json!(payload), "Success Create Payment Method", 201).into_response()
        }
        Err(error) => failed(&error.to_string()),
    }
}

/// `PUT /api/admin/payment-methods/{id}`
pub async fn update_method(Params(id): Params<String>, request: Request) -> Response {
    let Ok(input) = request.validate::<CreatePaymentMethodRequest>().await else {
        return validation_failed();
    };

    let Some(method) = find_method(&id).await else {
        return not_found("Payment Method Not Found");
    };

    if let Some(gateway_id) = input.payment_gateway_id.as_deref()
        && let Err(error) = validate_method_references(input.category_id, gateway_id).await
    {
        return error;
    }
    let image = match process_payment_method_image(input.image.as_deref()).await {
        Ok(image) => image,
        Err(message) => return failed(&message),
    };

    let mut method = method;
    // A non-nullable column has no "leave unchanged" value, so the update is
    // built from the fields the request actually sends.
    let mut update = method.update();
    if let Some(key) = input.key.as_deref() {
        update = update.key(key);
    }
    if let Some(name) = input.name.as_deref() {
        update = update.name(name);
    }
    if let Some(category_id) = input.category_id {
        update = update.category_id(category_id);
    }
    if let Some(gateway_id) = input.payment_gateway_id.as_deref() {
        update = update.payment_gateway_id(gateway_id);
    }
    if let Some(bank_code) = input.bank_code.as_deref() {
        update = update.bank_code(bank_code);
    }
    if let Some(image) = image.as_deref() {
        update = update.image(image);
    }
    if let Some(is_active) = input.is_active {
        update = update.is_active(is_active);
    }

    let result = update.await;

    match result {
        Ok(()) => {
            invalidate_caches().await;
            let reloaded = find_method(&id).await.unwrap_or(method);
            ApiResponse::success(
                serde_json::json!(method_payload(reloaded).await),
                "Success",
                200,
            )
            .into_response()
        }
        Err(error) => failed(&error.to_string()),
    }
}

/// `PATCH|POST /api/admin/payment-methods/{id}/toggle`
pub async fn toggle_method(Params(id): Params<String>, request: Request) -> Response {
    let Some(method) = find_method(&id).await else {
        return not_found("Payment Method Not Found");
    };

    // PHP's `$request->boolean('is_active')`: the value may be a JSON boolean
    // or a string such as "1"/"true", in the body or the query string.
    let requested = toggle_flag(&request);
    let new_status = requested.unwrap_or(!method.is_active);

    let mut method = method;
    match method.update().is_active(new_status).await {
        Ok(()) => {
            invalidate_caches().await;
            let message = if new_status {
                "Payment method activated"
            } else {
                "Payment method deactivated"
            };
            ApiResponse::success(
                serde_json::json!(method_payload(method).await),
                message,
                200,
            )
            .into_response()
        }
        Err(error) => failed(&error.to_string()),
    }
}

/// `DELETE /api/admin/payment-methods/{id}`
pub async fn delete_method(Params(id): Params<String>) -> Response {
    let Some(method) = find_method(&id).await else {
        return not_found("Payment Method Not Found");
    };

    match method.delete().await {
        Ok(()) => {
            invalidate_caches().await;
            ApiResponse::success(serde_json::json!(null), "Success Delete Payment Method", 200).into_response()
        }
        Err(error) => failed(&error.to_string()),
    }
}

/// Check the foreign keys the request names, as the `exists` rules do.
/// Load a method's relations and build its API payload.
/// Bump both discovery cache versions after a write.
/// `GET /api/admin/payment-categories/{id}`
/// `GET /api/admin/payment-methods/{id}`
pub async fn show_method(Params(id): Params<String>) -> Response {
    match find_method(&id).await {
        Some(method) => {
            ApiResponse::success(serde_json::json!(method_payload(method).await), "Success", 200)
                .into_response()
        }
        None => not_found("Payment Method Not Found"),
    }
}

/// Check the foreign keys the request names, as the `exists` rules do.
async fn validate_method_references(category_id: Option<i64>, gateway_id: &str) -> Result<(), Response> {
    if let Some(category_id) = category_id
        && PaymentCategory::find(category_id).await.ok().flatten().is_none()
    {
        return Err(validation_failed());
    }

    if PaymentGateway::find(gateway_id.to_owned()).await.ok().flatten().is_none() {
        return Err(validation_failed());
    }

    Ok(())
}

/// Load a method's relations and build its API payload.
async fn method_payload(method: PaymentMethod) -> PaymentMethodResponse {
    let category = match method.category_id {
        Some(id) => PaymentCategory::find(id).await.ok().flatten(),
        None => None,
    };
    let gateway = match method.payment_gateway_id.clone() {
        Some(id) => PaymentGateway::find(id).await.ok().flatten(),
        None => None,
    };

    PaymentMethodResponse::from(crate::models::response::discovery::PaymentMethodView {
        method,
        category,
        gateway,
    })
}

/// Read PHP's `boolean('is_active')`: true, "1", "on", "yes", "true".
fn toggle_flag(request: &Request) -> Option<bool> {
    if let Ok(body) = request.json::<serde_json::Value>()
        && let Some(value) = body.get("is_active")
    {
        return match value {
            serde_json::Value::Bool(value) => Some(*value),
            serde_json::Value::String(text) => Some(truthy_flag(text)),
            serde_json::Value::Number(number) => Some(number.as_i64().unwrap_or(0) != 0),
            _ => None,
        };
    }

    query(request, "is_active").map(|value| truthy_flag(value.as_str()))
}

fn truthy_flag(value: &str) -> bool {
    matches!(value.to_ascii_lowercase().as_str(), "1" | "true" | "on" | "yes")
}

/// Mirror `PaymentService::processPaymentMethodImage`:
/// - Decode `data:image/*;base64,...` URIs, reject SVG, verify PNG/JPEG/WebP magic bytes,
///   and write to `storage/app/public/payment-methods/pm_<uuid>.<ext>`.
/// - Strip `/storage/` URL prefixes to store the relative disk path.
async fn process_payment_method_image(image: Option<&str>) -> Result<Option<String>, String> {
    let Some(raw) = image.filter(|value| !value.is_empty()) else {
        return Ok(image.map(str::to_owned));
    };

    if raw.starts_with("data:image/") {
        if let Some((header, encoded)) = raw.split_once(";base64,") {
            if header.to_ascii_lowercase().contains("svg") {
                return Err(String::from(
                    "SVG images are not allowed. Use PNG, JPG or WebP.",
                ));
            }

            use base64::Engine as _;
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(encoded.trim())
                .map_err(|_| String::from("Invalid image data."))?;

            let ext = if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
                "jpg"
            } else if bytes.starts_with(&[0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A]) {
                "png"
            } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
                "webp"
            } else {
                return Err(String::from(
                    "Unsupported image format. Use PNG, JPG or WebP.",
                ));
            };

            let relative = format!("payment-methods/pm_{}.{ext}", uuid::Uuid::new_v4());
            let disk_path = std::path::Path::new("storage/app/public").join(&relative);
            if let Some(parent) = disk_path.parent() {
                tokio::fs::create_dir_all(parent)
                    .await
                    .map_err(|error| format!("Failed to create image directory: {error}"))?;
            }
            tokio::fs::write(&disk_path, &bytes)
                .await
                .map_err(|error| format!("Failed to save payment method image: {error}"))?;

            return Ok(Some(relative));
        }

        return Ok(Some(raw.to_owned()));
    }

    if let Some((_, relative)) = raw.rsplit_once("/storage/") {
        return Ok(Some(relative.to_owned()));
    }

    Ok(Some(raw.to_owned()))
}
