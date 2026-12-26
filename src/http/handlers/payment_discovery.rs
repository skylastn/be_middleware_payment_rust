//! Payment discovery endpoints (`PaymentController` reads).
//!
//! The JSON shapes match `PaymentMethodResource`, `PaymentCategoryResource`,
//! and `PaymentGatewayResource`, so the existing React backoffice keeps working.

use crate::models::response::payment::{
    PaymentCategoryResponse, PaymentGatewayResponse, PaymentMethodResponse,
};
use laravel::http::{Request, Response};
use laravel::prelude::*;


use crate::models::{PaymentCategory, PaymentGateway, PaymentMethod};
use crate::models::response::discovery::{MethodFilters, PaymentMethodView};
use crate::services::payment::payment_discovery_service::PaymentDiscoveryService;
use crate::support::ApiResponse;




impl From<PaymentCategory> for PaymentCategoryResponse {
    fn from(category: PaymentCategory) -> Self {
        Self {
            id: category.id,
            key: category.key,
            title: category.title,
            detail: category.detail,
            created_at: category.created_at.map(crate::support::FormatHelper::format_timestamp),
            updated_at: category.updated_at.map(crate::support::FormatHelper::format_timestamp),
        }
    }
}

impl From<PaymentGateway> for PaymentGatewayResponse {
    fn from(gateway: PaymentGateway) -> Self {
        Self {
            id: gateway.id,
            key: gateway.key,
            name: gateway.name,
            description: gateway.description,
            created_at: gateway.created_at.map(crate::support::FormatHelper::format_timestamp),
            updated_at: gateway.updated_at.map(crate::support::FormatHelper::format_timestamp),
        }
    }
}

impl From<PaymentMethodView> for PaymentMethodResponse {
    fn from(view: PaymentMethodView) -> Self {
        let image_url = image_url(view.method.image.as_deref());
        let category = view.category.map(PaymentCategoryResponse::from);
        let r#type = category.as_ref().map(|category| category.key.clone());

        Self {
            id: view.method.id,
            key: view.method.key,
            name: view.method.name,
            category_id: view.method.category_id,
            r#type,
            payment_gateway_id: view.method.payment_gateway_id,
            payment_gateway: view.gateway.map(PaymentGatewayResponse::from),
            bank_code: view.method.bank_code,
            image: view.method.image,
            image_url,
            is_active: view.method.is_active,
            category,
            created_at: view.method.created_at.map(crate::support::FormatHelper::format_timestamp),
            updated_at: view.method.updated_at.map(crate::support::FormatHelper::format_timestamp),
        }
    }
}

impl PaymentMethodResponse {
    /// Same payload as [`From<PaymentMethodView>`], with `image_url` signed.
    ///
    /// The media bucket disables anonymous access, so the stored key has to be turned
    /// into a presigned URL when it is handed to a browser.
    pub async fn from_view_signed(view: PaymentMethodView) -> Self {
        let stored = view.method.image.clone();
        let mut response = Self::from(view);
        response.image_url = signed_image_url(stored.as_deref()).await;

        response
    }
}

/// Build the public URL of a stored image, as the resource does.
fn image_url(image: Option<&str>) -> Option<String> {
    let image = image.filter(|image| !image.is_empty())?;

    if image.starts_with("http://") || image.starts_with("https://") {
        return Some(image.to_owned());
    }

    let relative = image.strip_prefix("storage/").unwrap_or(image);
    let relative = relative.trim_start_matches('/');
    let base = laravel::config().app.url.trim_end_matches('/').to_owned();

    Some(format!("{base}/storage/{relative}"))
}

/// `image_url` with the object re-signed when media lives in a private bucket.
async fn signed_image_url(image: Option<&str>) -> Option<String> {
    let image = image.filter(|image| !image.is_empty())?;

    if crate::support::media_storage::is_s3_active() {
        return Some(crate::support::media_storage::resolve_url(image).await);
    }

    image_url(Some(image))
}

/// `GET /api/payment/getPaymentCategory`
pub async fn get_payment_category(request: Request) -> laravel::Result<Response> {
    let paginated = query(&request, "page").is_some()
        || query(&request, "search").is_some()
        || query(&request, "per_page").is_some()
        || query(&request, "perPage").is_some();

    if paginated || request.authenticated().await? {
        return paginated_category_response(&request).await;
    }

    let categories = PaymentDiscoveryService::list_categories().await?;
    let payload: Vec<PaymentCategoryResponse> = categories.into_iter().map(Into::into).collect();

    Ok(ApiResponse::success(serde_json::json!(payload), "Success", 200).into_response())
}

async fn paginated_category_response(request: &Request) -> laravel::Result<Response> {
    let per_page = crate::support::PaginationHelper::per_page(
        query(request, "per_page").or(query(request, "perPage")).as_deref(),
        crate::support::pagination_helper::DEFAULT_PER_PAGE,
        crate::support::pagination_helper::MAX_PER_PAGE,
    );
    let page: u64 = query(request, "page")
        .and_then(|page| page.parse().ok())
        .unwrap_or(1)
        .max(1);
    let search = query(request, "search");

    let mut query = PaymentCategory::query();
    if let Some(search) = search.as_deref().filter(|search| !search.is_empty()) {
        let pattern = format!("%{search}%");
        query = query.filter(PaymentCategory::key.like(&pattern) | PaymentCategory::title.like(&pattern));
    }

    let total = query.clone().count().await?;
    let rows = query
        .order_by(PaymentCategory::id.desc())
        .offset((page - 1) * per_page)
        .limit(per_page)
        .get()
        .await?;

    let payload: Vec<PaymentCategoryResponse> = rows.into_iter().map(Into::into).collect();

    Ok(ApiResponse::pagination(total, per_page, page, serde_json::json!(payload)).into_response())
}

/// `GET /api/payment/getPaymentMethod`
pub async fn get_payment_method(request: Request) -> laravel::Result<Response> {
    let paginated = query(&request, "page").is_some()
        || query(&request, "search").is_some()
        || query(&request, "per_page").is_some()
        || query(&request, "perPage").is_some();

    if paginated || request.authenticated().await? {
        return paginated_method_response(&request).await;
    }

    let filters = method_filters(&request, true);
    let methods = PaymentDiscoveryService::list_methods(&filters).await?;
    let payload: Vec<PaymentMethodResponse> = methods.into_iter().map(Into::into).collect();

    Ok(ApiResponse::success(serde_json::json!(payload), "Success", 200).into_response())
}

async fn paginated_method_response(request: &Request) -> laravel::Result<Response> {
    let per_page = crate::support::PaginationHelper::per_page(
        query(request, "per_page").or(query(request, "perPage")).as_deref(),
        crate::support::pagination_helper::DEFAULT_PER_PAGE,
        crate::support::pagination_helper::MAX_PER_PAGE,
    );
    let page: u64 = query(request, "page")
        .and_then(|page| page.parse().ok())
        .unwrap_or(1)
        .max(1);

    let filters = method_filters(request, false);
    let all = PaymentDiscoveryService::list_methods(&filters).await?;
    let total = all.len() as u64;
    let start = ((page - 1) * per_page) as usize;

    let payload: Vec<PaymentMethodResponse> = all
        .into_iter()
        .skip(start)
        .take(per_page as usize)
        .map(Into::into)
        .collect();

    Ok(ApiResponse::pagination(total, per_page, page, serde_json::json!(payload)).into_response())
}

/// `GET /api/payment/getDetailPaymentMethod`
pub async fn get_detail_payment_method(request: Request) -> laravel::Result<Response> {
    let key = query(&request, "key").or_else(|| query(&request, "value"));
    let gateway_id = query(&request, "payment_gateway_id").or_else(|| query(&request, "paymentGatewayId"));
    let gateway_key = query(&request, "payment_gateway_key")
        .or_else(|| query(&request, "paymentGatewayKey"))
        .or_else(|| query(&request, "from"));

    let authenticated = request.authenticated().await?;
    let only_active = if authenticated { None } else { Some(true) };

    let detail =
        PaymentDiscoveryService::detail_method(key.as_deref(), gateway_id.as_deref(), only_active, gateway_key.as_deref())
            .await?;

    let payload = match detail {
        Some(view) => Some(PaymentMethodResponse::from_view_signed(view).await),
        None => None,
    };

    Ok(ApiResponse::success(serde_json::json!(payload), "Success", 200).into_response())
}

/// `GET /api/payment/category/{id}`
pub async fn show_payment_category(Params(route_id): Params<String>) -> Response {
    let found = match route_id.parse::<i64>() {
        Ok(id) => PaymentCategory::find(id).await.unwrap_or(None),
        Err(_) => None,
    };

    match found {
        Some(category) => {
            ApiResponse::success(serde_json::json!(PaymentCategoryResponse::from(category)), "Success", 200)
                .into_response()
        }
        None => ApiResponse::failed_simple(
            serde_json::json!("Payment Category Not Found"),
            "Not Found",
            404,
        )
        .into_response(),
    }
}

/// `GET /api/payment/method/{id}`
pub async fn show_payment_method(Params(route_id): Params<String>) -> Response {
    let method = match route_id.parse::<i64>() {
        Ok(id) => PaymentMethod::find(id).await.unwrap_or(None),
        Err(_) => None,
    };

    let Some(method) = method else {
        return ApiResponse::failed_simple(
            serde_json::json!("Payment Method Not Found"),
            "Not Found",
            404,
        )
        .into_response();
    };

    // Reuse the detail query so the payload carries the same relations.
    let view = PaymentDiscoveryService::detail_method(Some(&method.key), None, None, None)
        .await
        .unwrap_or(None);

    let payload = match view {
        Some(view) => PaymentMethodResponse::from_view_signed(view).await,
        None => {
            PaymentMethodResponse::from_view_signed(PaymentMethodView {
                method,
                category: None,
                gateway: None,
            })
            .await
        }
    };

    ApiResponse::success(serde_json::json!(payload), "Success", 200).into_response()
}

/// Read the method filters shared by the list and paginated endpoints.
fn method_filters(request: &Request, only_active: bool) -> MethodFilters {
    let categories_key = query(request, "categoriesKey")
        .map(|value| {
            value
                .split(',')
                .map(|item| item.trim().to_owned())
                .filter(|item| !item.is_empty())
                .collect()
        })
        .unwrap_or_default();

    // PHP's `$request->has('is_active') ? $request->boolean('is_active') : null`
    // (the public list forces `true` when it isn't paginated).
    let is_active = if only_active {
        Some(true)
    } else {
        query(request, "is_active")
            .filter(|value| value != "all")
            .map(|value| matches!(value.to_ascii_lowercase().as_str(), "1" | "true" | "on" | "yes"))
    };

    MethodFilters {
        categories_key,
        payment_gateway_id: query(request, "payment_gateway_id").or_else(|| query(request, "paymentGatewayId")),
        payment_gateway_key: query(request, "payment_gateway_key")
            .or_else(|| query(request, "paymentGatewayKey"))
            .or_else(|| query(request, "from")),
        is_active,
        search: query(request, "search"),
    }
}

/// Read one query-string parameter from the request URI.
///
/// Laravel's own accessor is crate-private, so the query string is decoded
/// here; `+` is a space and `%XX` escapes, as in form encoding.
fn query(request: &Request, name: &str) -> Option<String> {
    let query = request.uri().query()?;

    query.split('&').find_map(|pair| {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        (percent_decode(key) == name).then(|| percent_decode(value))
    })
}

fn percent_decode(value: &str) -> String {
    let bytes = value.replace('+', " ");
    let bytes = bytes.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;

    while index < bytes.len() {
        if bytes[index] == b'%'
            && index + 2 < bytes.len()
            && let Ok(byte) = u8::from_str_radix(&bytes[index + 1..index + 3].iter().map(|b| *b as char).collect::<String>(), 16)
        {
            decoded.push(byte);
            index += 3;
            continue;
        }

        decoded.push(bytes[index]);
        index += 1;
    }

    String::from_utf8_lossy(&decoded).into_owned()
}
