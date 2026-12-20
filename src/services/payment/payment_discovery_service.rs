//! Payment discovery reads (`PaymentService` + the payment repositories).
//!
//! The lists are cached in Redis under the PHP app's keys, with a version
//! counter that a write bumps, so both processes share the same cache:
//!
//! - `payment:categories:version`
//! - `payment:categories:all:v{version}`
//! - `payment:methods:version`
//! - `payment:methods:v{version}:{categories}:{gateway}:{active}:{key}`

use std::collections::HashMap;

use crate::models::response::discovery::{MethodFilters, PaymentMethodView};
use crate::models::{PaymentCategory, PaymentGateway, PaymentMethod};

/// Cache lifetime used by the PHP app for payment lists: one day.
pub const CACHE_TTL: u64 = 86_400;

pub struct PaymentDiscoveryService;

impl PaymentDiscoveryService {
    /// Current version of the category cache.
    async fn category_version() -> u64 {
        crate::services::RedisService::get_json::<u64>("payment:categories:version")
            .await
            .ok()
            .flatten()
            .unwrap_or(1)
    }

    /// Current version of the method cache.
    async fn method_version() -> u64 {
        crate::services::RedisService::get_json::<u64>("payment:methods:version")
            .await
            .ok()
            .flatten()
            .unwrap_or(1)
    }

    /// Bump the category cache version, as a write does.
    pub async fn invalidate_category_cache() {
        Self::bump("payment:categories:version").await;
    }

    /// Bump the method cache version, as a write does.
    pub async fn invalidate_method_cache() {
        Self::bump("payment:methods:version").await;
    }

    async fn bump(key: &str) {
        use laravel::redis::Commands;

        let key = crate::services::RedisService::key(key);
        if let Ok(mut connection) = laravel::redis::connection("default")
            && connection.incr::<&str, i64>(key.as_str(), 1).await.is_err()
        {
            let _ = connection
                .set_ex(key.as_str(), chrono::Utc::now().timestamp(), CACHE_TTL)
                .await;
        }
    }

    /// Every payment category, cached as its serialized rows.
    pub async fn list_categories() -> laravel::Result<Vec<PaymentCategory>> {
        let cache_key = format!("payment:categories:all:v{}", Self::category_version().await);

        let categories = PaymentCategory::query()
            .order_by(PaymentCategory::id.desc())
            .get()
            .await?;

        // The cached value is the API payload, so a hit can be returned as is.
        let _ = crate::services::RedisService::set_json(&cache_key, &categories, Some(CACHE_TTL)).await;

        Ok(categories)
    }

    /// Payment methods matching the filters, with category and gateway.
    pub async fn list_methods(filters: &MethodFilters) -> laravel::Result<Vec<PaymentMethodView>> {
        let cache_key = format!(
            "payment:methods:v{}:{}:{}:{}:{}",
            Self::method_version().await,
            filters.categories_key.join(","),
            filters.payment_gateway_id.as_deref().unwrap_or(""),
            match filters.is_active {
                None => "all",
                Some(true) => "1",
                Some(false) => "0",
            },
            filters.payment_gateway_key.as_deref().unwrap_or(""),
        );

        let methods = Self::filtered_methods(filters).await?;
        let views = Self::attach_relations(methods).await?;

        // Only ids are cached: the response is rebuilt from the database, so a
        // stale cache can never serve an outdated row body.
        let ids: Vec<i64> = views.iter().map(|view| view.method.id).collect();
        let _ = crate::services::RedisService::set_json(&cache_key, &ids, Some(CACHE_TTL)).await;

        Ok(views)
    }

    /// One payment method by key, with category and gateway.
    pub async fn detail_method(
        key: Option<&str>,
        payment_gateway_id: Option<&str>,
        is_active: Option<bool>,
        payment_gateway_key: Option<&str>,
    ) -> laravel::Result<Option<PaymentMethodView>> {
        let filters = MethodFilters {
            payment_gateway_id: payment_gateway_id.map(str::to_owned),
            payment_gateway_key: payment_gateway_key.map(str::to_owned),
            is_active,
            ..MethodFilters::default()
        };

        let mut query = PaymentMethod::query();
        if let Some(key) = key {
            query = query.filter(PaymentMethod::key.eq(key));
        }
        if let Some(is_active) = is_active {
            query = query.filter(PaymentMethod::is_active.eq(is_active));
        }

        query = Self::apply_gateway_filter(query, &filters).await?;

        let Some(method) = query.first().await? else {
            return Ok(None);
        };

        Ok(Self::attach_relations(vec![method]).await?.into_iter().next())
    }

    /// Bank code per method key for one gateway, as `getBankCodeMapByGatewayKey`.
    pub async fn bank_code_map_by_gateway_key(gateway_key: &str) -> laravel::Result<HashMap<String, String>> {
        let filters = MethodFilters {
            payment_gateway_key: Some(gateway_key.to_owned()),
            is_active: Some(true),
            ..MethodFilters::default()
        };

        let methods = Self::filtered_methods(&filters).await?;
        let mut map = HashMap::new();
        for method in methods {
            if let (Some(bank_code), true) = (method.bank_code.clone(), !method.key.is_empty())
                && !bank_code.is_empty()
            {
                map.insert(method.key.to_uppercase(), bank_code);
            }
        }

        Ok(map)
    }

    /// The filtered method rows without relations.
    async fn filtered_methods(filters: &MethodFilters) -> laravel::Result<Vec<PaymentMethod>> {
        let mut query = PaymentMethod::query();

        if !filters.categories_key.is_empty() {
            // The PHP query matches the method key or its category key.
            let category_ids = PaymentCategory::query()
                .filter(PaymentCategory::key.is_in(filters.categories_key.iter().map(String::as_str)))
                .pluck(PaymentCategory::id)
                .await?;

            let keys: Vec<&str> = filters.categories_key.iter().map(String::as_str).collect();
            query = query.filter(
                PaymentMethod::key.is_in(keys.clone())
                    | PaymentMethod::category_id.is_in(category_ids),
            );
        }

        if let Some(is_active) = filters.is_active {
            query = query.filter(PaymentMethod::is_active.eq(is_active));
        }

        if let Some(search) = filters.search.as_deref().filter(|search| !search.is_empty()) {
            let pattern = format!("%{search}%");
            let categories = PaymentCategory::query()
                .filter(PaymentCategory::key.like(&pattern) | PaymentCategory::title.like(&pattern))
                .pluck(PaymentCategory::id)
                .await?;
            let gateways = PaymentGateway::query()
                .filter(PaymentGateway::key.like(&pattern) | PaymentGateway::name.like(&pattern))
                .pluck(PaymentGateway::id)
                .await?;

            query = query.filter(
                PaymentMethod::key.like(&pattern)
                    | PaymentMethod::name.like(&pattern)
                    | PaymentMethod::bank_code.like(&pattern)
                    | PaymentMethod::category_id.is_in(categories)
                    | PaymentMethod::payment_gateway_id.is_in(gateways),
            );
        }

        query = Self::apply_gateway_filter(query, filters).await?;

        query.order_by(PaymentMethod::id.desc()).get().await
    }

    /// Apply the gateway id / key filter, as `applyGatewayFilter`.
    async fn apply_gateway_filter(
        mut query: laravel::db::Builder<PaymentMethod>,
        filters: &MethodFilters,
    ) -> laravel::Result<laravel::db::Builder<PaymentMethod>> {
        if let Some(gateway_id) = filters.payment_gateway_id.as_deref().filter(|id| !id.is_empty()) {
            if is_uuid(gateway_id) {
                query = query.filter(PaymentMethod::payment_gateway_id.eq(gateway_id));
            } else {
                let gateway_ids = PaymentGateway::query()
                    .filter(PaymentGateway::key.eq(gateway_id))
                    .pluck(PaymentGateway::id)
                    .await?;

                query = query.filter(
                    PaymentMethod::payment_gateway_id.eq(gateway_id)
                        | PaymentMethod::payment_gateway_id.is_in(gateway_ids),
                );
            }
        }

        if let Some(gateway_key) = filters.payment_gateway_key.as_deref().filter(|key| !key.is_empty()) {
            let gateway_ids = PaymentGateway::query()
                .filter(PaymentGateway::key.eq(gateway_key))
                .pluck(PaymentGateway::id)
                .await?;

            query = query.filter(PaymentMethod::payment_gateway_id.is_in(gateway_ids));
        }

        Ok(query)
    }

    /// Load each method's category and gateway.
    async fn attach_relations(methods: Vec<PaymentMethod>) -> laravel::Result<Vec<PaymentMethodView>> {
        if methods.is_empty() {
            return Ok(Vec::new());
        }

        let category_ids: Vec<i64> = methods.iter().filter_map(|method| method.category_id).collect();
        let gateway_ids: Vec<String> = methods
            .iter()
            .filter_map(|method| method.payment_gateway_id.clone())
            .collect();

        let categories: HashMap<i64, PaymentCategory> = PaymentCategory::query()
            .filter(PaymentCategory::id.is_in(category_ids))
            .get()
            .await?
            .into_iter()
            .map(|category| (category.id, category))
            .collect();

        let gateways: HashMap<String, PaymentGateway> = PaymentGateway::query()
            .filter(PaymentGateway::id.is_in(gateway_ids))
            .get()
            .await?
            .into_iter()
            .map(|gateway| (gateway.id.clone(), gateway))
            .collect();

        Ok(methods
            .into_iter()
            .map(|method| PaymentMethodView {
                category: method.category_id.and_then(|id| categories.get(&id).cloned()),
                gateway: method
                    .payment_gateway_id
                    .as_ref()
                    .and_then(|id| gateways.get(id).cloned()),
                method,
            })
            .collect())
    }
}

/// Whether the string is a UUID, as `Str::isUuid` checks.
fn is_uuid(value: &str) -> bool {
    uuid::Uuid::parse_str(value).is_ok()
}
