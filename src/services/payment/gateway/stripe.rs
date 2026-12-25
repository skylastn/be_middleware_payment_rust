//! Stripe adapter (`StripeService`).
//!
//! The hosted Checkout flow is the default: it creates a Checkout Session and
//! returns its URL for the client to redirect to. The direct PaymentIntent
//! flow is entered only when the request names a [`DirectFlow`] value.
//!
//! The surcharge is either calculated here (`middleware_calc`), left to Stripe
//! (`stripe_automatic`), or skipped (`none`), exactly as the PHP service.

use crate::enums::{DirectFlow, OrderStatus, SurchargeMode};
use crate::models::{Order, Project};
use crate::models::request::payment::OrderRequest;
use crate::models::response::gateway::OrderCreationResult;
use crate::exceptions::GatewayError;
use crate::services::{OrderService, PaymentRepositoryService};
use crate::support::OrderIdGenerator;

/// Currencies Stripe charges in whole units.
const ZERO_DECIMAL_CURRENCIES: &[&str] = &[
    "bif", "clp", "djf", "gnf", "jpy", "kmf", "krw", "mga", "pyg", "rwf", "ugx", "vnd", "vuv", "xaf", "xof", "xpf",
];

/// The resolved surcharge of a Stripe order.
#[derive(Debug, Clone, PartialEq)]
pub struct Surcharge {
    pub mode: SurchargeMode,
    pub fee_amount_raw: f64,
    /// In the smallest currency unit.
    pub fee_amount: i64,
    /// In the smallest currency unit.
    pub gross_amount: i64,
    pub label: String,
}

/// Convert an amount to Stripe's smallest currency unit.
pub fn to_smallest_unit(amount: f64, currency: &str) -> i64 {
    let currency = currency.trim().to_lowercase();

    if ZERO_DECIMAL_CURRENCIES.contains(&currency.as_str()) {
        amount.round() as i64
    } else {
        (amount * 100.0).round() as i64
    }
}

/// Look up a parameter under `stripe.{key}` (nested object or literal dotted
/// key), then top-level `{key}`, then the repository configuration.
fn stripe_param(payload: &serde_json::Value, key: &str) -> Option<serde_json::Value> {
    payload
        .pointer(&format!("/stripe/{key}"))
        .or_else(|| payload.get(format!("stripe.{key}")))
        .or_else(|| payload.get(key))
        .cloned()
}

/// Resolve the surcharge of a request, as `resolveSurcharge`.
pub fn resolve_surcharge(payload: &serde_json::Value, repository: &crate::models::PaymentRepository, raw_amount: f64, currency: &str) -> Surcharge {
    let lookup = |key: &str| -> Option<serde_json::Value> {
        stripe_param(payload, key).or_else(|| repository.credential(key).cloned())
    };

    let raw_mode = lookup("surcharge_mode")
        .or_else(|| lookup("surchargeMode"))
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_else(|| String::from(SurchargeMode::MiddlewareCalc.as_str()));
    let mode = SurchargeMode::from_name(Some(&raw_mode)).unwrap_or(SurchargeMode::MiddlewareCalc);

    if mode.is_stripe_automatic() {
        return Surcharge {
            mode: SurchargeMode::StripeAutomatic,
            fee_amount_raw: 0.0,
            fee_amount: 0,
            gross_amount: to_smallest_unit(raw_amount, currency),
            label: String::new(),
        };
    }

    if mode.is_middleware_calc() {
        let (default_percent, default_fixed) = match currency.to_lowercase().as_str() {
            "myr" => (3.0, 1.00),
            "idr" => (2.9, 2000.0),
            "usd" => (2.9, 0.30),
            "sgd" => (3.4, 0.50),
            _ => (2.9, 0.0),
        };

        let percent = lookup("surcharge_percent")
            .or_else(|| lookup("surchargePercent"))
            .and_then(|value| value.as_f64().or_else(|| value.as_str().and_then(|text| text.parse().ok())))
            .unwrap_or(default_percent);
        let fixed = lookup("surcharge_fixed")
            .or_else(|| lookup("surchargeFixed"))
            .and_then(|value| value.as_f64().or_else(|| value.as_str().and_then(|text| text.parse().ok())))
            .unwrap_or(default_fixed);
        let label = lookup("surcharge_label")
            .or_else(|| lookup("surchargeLabel"))
            .and_then(|value| value.as_str().map(str::to_owned))
            .unwrap_or_else(|| String::from("Processing Fee"));

        if percent > 0.0 || fixed > 0.0 {
            let p = percent / 100.0;
            if p < 1.0 {
                let gross_raw = ((raw_amount + fixed) / (1.0 - p)).ceil();
                let fee_raw = (gross_raw - raw_amount).max(0.0);

                let fee_smallest = to_smallest_unit(fee_raw, currency);
                let base_smallest = to_smallest_unit(raw_amount, currency);

                return Surcharge {
                    mode: SurchargeMode::MiddlewareCalc,
                    fee_amount_raw: fee_raw,
                    fee_amount: fee_smallest,
                    gross_amount: base_smallest + fee_smallest,
                    label,
                };
            }
        }
    }

    Surcharge {
        mode: SurchargeMode::None,
        fee_amount_raw: 0.0,
        fee_amount: 0,
        gross_amount: to_smallest_unit(raw_amount, currency),
        label: String::new(),
    }
}

/// Create an order and its Stripe Checkout Session (or PaymentIntent).
pub async fn create_order(
    project: &Project,
    request: &OrderRequest,
) -> Result<(Order, OrderCreationResult), GatewayError> {
    let repository = PaymentRepositoryService::resolve(
        "stripe",
        Some(request.mode),
        request.payment_repository_id.as_deref(),
    )
    .await?
    .ok_or_else(|| GatewayError::new("Payment Repository Not Found"))?;

    let secret_key = repository.credential_str("stripe_secretkey").unwrap_or_default().to_owned();
    if secret_key.is_empty() {
        return Err(GatewayError::new("Stripe Secret Key Not Configured"));
    }

    let publishable_key = repository.credential_str("stripe_publishablekey").map(str::to_owned);
    let order_id = OrderIdGenerator::generate().await?;
    let reference = request.reference(project);
    let currency = request
        .currency
        .clone()
        .unwrap_or_else(|| String::from("idr"))
        .to_lowercase();
    let raw_amount = request.amount;
    let amount = to_smallest_unit(raw_amount, &currency);
    let product_name = request
        .product_details
        .clone()
        .unwrap_or_else(|| String::from("Payment"));
    let return_url = request
        .return_url
        .clone()
        .unwrap_or_else(|| project.callback.clone());

    let surcharge = resolve_surcharge(&request.raw, &repository, raw_amount, &currency);
    let flow_value = stripe_param(&request.raw, "flow")
        .or_else(|| stripe_param(&request.raw, "payment_flow"))
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_default();
    let is_direct = DirectFlow::is_direct(&flow_value);

    let (order, response) = if is_direct {
        direct_flow(
            project,
            request,
            &repository,
            &secret_key,
            &order_id,
            &reference,
            &currency,
            &surcharge,
            amount,
        )
        .await?
    } else {
        hosted_checkout(
            project,
            request,
            &repository,
            &secret_key,
            &order_id,
            &reference,
            &currency,
            &surcharge,
            amount,
            &product_name,
            &return_url,
        )
        .await?
    };

    let mut response = response;
    if let Some(publishable_key) = publishable_key {
        response["publishable_key"] = serde_json::json!(publishable_key);
    }
    if surcharge.mode.is_middleware_calc() && surcharge.fee_amount > 0 {
        response["surcharge"] = serde_json::json!({
            "mode": surcharge.mode.as_str(),
            "base_amount": amount,
            "fee_amount": surcharge.fee_amount,
            "gross_amount": surcharge.gross_amount,
            "fee_label": surcharge.label,
        });
    } else if surcharge.mode.is_stripe_automatic() {
        response["surcharge"] = serde_json::json!({"mode": "stripe_automatic"});
    }

    Ok((
        order,
        OrderCreationResult {
            message: String::from("Success Create Order"),
            link: response.get("link").and_then(serde_json::Value::as_str).map(str::to_owned),
            data: response,
        },
    ))
}

/// The hosted Checkout flow, the default.
#[allow(clippy::too_many_arguments)]
async fn hosted_checkout(
    project: &Project,
    request: &OrderRequest,
    repository: &crate::models::PaymentRepository,
    secret_key: &str,
    order_id: &str,
    reference: &str,
    currency: &str,
    surcharge: &Surcharge,
    amount: i64,
    product_name: &str,
    return_url: &str,
) -> Result<(Order, serde_json::Value), GatewayError> {
    let success_url = if return_url.is_empty() { project.callback.clone() } else { return_url.to_owned() };
    let cancel_url = if project.callback.is_empty() { success_url.clone() } else { project.callback.clone() };

    if success_url.is_empty() && cancel_url.is_empty() {
        return Err(GatewayError::new(
            "Project callback URL or returnUrl is required for Stripe hosted checkout (URL flow)",
        ));
    }

    // Let the return page verify the session.
    let success_url = if success_url.contains("{CHECKOUT_SESSION_ID}") {
        success_url
    } else {
        let glue = if success_url.contains('?') { '&' } else { '?' };
        format!("{success_url}{glue}session_id={{CHECKOUT_SESSION_ID}}")
    };

    let payment_method = request
        .payment_method
        .as_deref()
        .and_then(crate::enums::StripePaymentMethodType::from_name);

    let mut line_items = vec![serde_json::json!({
        "price_data": {
            "currency": currency,
            "unit_amount": amount,
            "product_data": {"name": product_name},
        },
        "quantity": 1,
    })];
    if surcharge.mode.is_middleware_calc() && surcharge.fee_amount > 0 {
        line_items.push(serde_json::json!({
            "price_data": {
                "currency": currency,
                "unit_amount": surcharge.fee_amount,
                "product_data": {"name": surcharge.label},
            },
            "quantity": 1,
        }));
    }

    let mut metadata = serde_json::json!({
        "reference": reference,
        "order_id": order_id,
        "surcharge_mode": surcharge.mode.as_str(),
    });
    if surcharge.mode.is_middleware_calc() && surcharge.fee_amount > 0 {
        metadata["base_amount"] = serde_json::json!(amount.to_string());
        metadata["fee_amount"] = serde_json::json!(surcharge.fee_amount.to_string());
        metadata["gross_amount"] = serde_json::json!(surcharge.gross_amount.to_string());
    }

    let mut customer_metadata = serde_json::Map::new();
    if let Some(first_name) = &request.first_name {
        customer_metadata.insert("first_name".into(), serde_json::json!(first_name));
    }
    if let Some(last_name) = &request.last_name {
        customer_metadata.insert("last_name".into(), serde_json::json!(last_name));
    }
    if let Some(phone) = &request.phone {
        customer_metadata.insert("phone".into(), serde_json::json!(phone));
    }
    if let Some(address) = &request.address {
        customer_metadata.insert("address".into(), serde_json::json!(address));
    }
    if !customer_metadata.is_empty() {
        metadata["customer"] = serde_json::json!(serde_json::Value::Object(customer_metadata).to_string());
    }

    let mut params = serde_json::json!({
        "line_items": line_items,
        "mode": "payment",
        "success_url": success_url,
        "cancel_url": cancel_url,
        "metadata": metadata,
        "payment_method_types": match payment_method {
            Some(method) => vec![method.as_str()],
            None => crate::enums::StripePaymentMethodType::default_checkout_values(),
        },
        "billing_address_collection": "required",
        "phone_number_collection": {"enabled": true},
        "payment_intent_data": {
            "description": product_name,
            "metadata": metadata,
        },
    });

    if surcharge.mode.is_stripe_automatic() {
        params["automatic_surcharge"] = serde_json::json!({"enabled": true});
    }
    if let Some(email) = &request.email {
        params["customer_email"] = serde_json::json!(email);
    }
    if let Some(minutes) = request.expiry_period.filter(|minutes| *minutes > 0) {
        let expires_at = jiff::Timestamp::now().as_second() + minutes * 60;
        // Stripe accepts 30 minutes to 24 hours from now.
        if expires_at > jiff::Timestamp::now().as_second() + 1800 {
            params["expires_at"] = serde_json::json!(expires_at);
        }
    }

    let order = laravel::model::create!(Order {
        id: order_id,
        payment_repository_id: None,
        r#type: project.r#type.clone(),
        reference: reference.to_owned(),
        name: request.customer_name(),
        payment_method: request.payment_method.clone().unwrap_or_default(),
        amount: request.amount_decimal(),
        expired_at: None,
        value: None,
        address: None,
        phone: None,
        status: Some(OrderStatus::Pending),
        mode: request.mode,
        email: request.email.clone(),
        request: Some(params.to_string()),
        response: None,
        callback: None,
        url: None,
        return_url: Some(success_url),
        notes: None,
        gateway_reference: None,
        gateway_bill_number: None,
    })
    .await?;

    let session = stripe_post(secret_key, "/v1/checkout/sessions", &params).await?;

    let url = session.get("url").and_then(serde_json::Value::as_str).map(str::to_owned);

    let mut order = order;
    laravel::model::update!(order {
        response: Some(session.to_string()),
        url: url.clone(),
        value: None::<String>,
        payment_repository_id: Some(repository.id.clone()),
    })
    .await?;

    OrderService::log_history(
        &order,
        OrderStatus::Pending,
        "ORDER_CREATE_STRIPE",
        Some("Order created with status PENDING (Hosted Checkout Flow)"),
        Some(&params),
        None,
    )
    .await?;

    let response = serde_json::json!({
        "reference": reference,
        "merchantOrderId": request.merchant_order_id,
        "status": session.get("status").cloned().unwrap_or(serde_json::Value::Null),
        "link": url,
        "data": session,
    });

    Ok((order, response))
}

/// The direct PaymentIntent flow, entered when the request names a flow.
#[allow(clippy::too_many_arguments)]
async fn direct_flow(
    project: &Project,
    request: &OrderRequest,
    repository: &crate::models::PaymentRepository,
    secret_key: &str,
    order_id: &str,
    reference: &str,
    currency: &str,
    surcharge: &Surcharge,
    amount: i64,
) -> Result<(Order, serde_json::Value), GatewayError> {
    let charge_amount = if surcharge.mode.is_middleware_calc() && surcharge.fee_amount > 0 {
        surcharge.gross_amount
    } else {
        amount
    };

    let mut metadata = serde_json::json!({
        "reference": reference,
        "order_id": order_id,
        "surcharge_mode": surcharge.mode.as_str(),
    });
    if surcharge.mode.is_middleware_calc() && surcharge.fee_amount > 0 {
        metadata["base_amount"] = serde_json::json!(amount.to_string());
        metadata["fee_amount"] = serde_json::json!(surcharge.fee_amount.to_string());
        metadata["gross_amount"] = serde_json::json!(surcharge.gross_amount.to_string());
    }

    let params = serde_json::json!({
        "amount": charge_amount,
        "currency": currency,
        "payment_method_types": ["card"],
        "description": request.product_details.clone().unwrap_or_else(|| String::from("Payment")),
        "metadata": metadata,
    });

    let card_provided_at_create = has_raw_card_data(&request.raw)
        || request
            .payment_method
            .as_deref()
            .is_some_and(|pm| pm.trim().starts_with("pm_"));

    let order = laravel::model::create!(Order {
        id: order_id,
        payment_repository_id: None,
        r#type: project.r#type.clone(),
        reference: reference.to_owned(),
        name: request.customer_name(),
        payment_method: request.payment_method.clone().unwrap_or_default(),
        amount: request.amount_decimal(),
        expired_at: None,
        value: None,
        address: None,
        phone: None,
        status: Some(OrderStatus::Pending),
        mode: request.mode,
        email: request.email.clone(),
        request: Some(params.to_string()),
        response: None,
        callback: None,
        url: None,
        return_url: Some(project.callback.clone()),
        notes: None,
        gateway_reference: None,
        gateway_bill_number: None,
    })
    .await?;

    crate::support::LogHelper::send_log(
        "Request Order Stripe",
        &serde_json::to_value(&order).unwrap_or(serde_json::Value::Null),
        Some(project.id),
        "request_order_stripe",
        "SYSTEM",
    )
    .await;

    let mut create_params = params.clone();
    if card_provided_at_create {
        let pm_spec = build_payment_method_spec(secret_key, &request.raw).await?;
        create_params["confirm"] = serde_json::json!(true);
        if let Some(pm_id) = pm_spec.as_str() {
            create_params["payment_method"] = serde_json::json!(pm_id);
        } else if let Some(map) = create_params.as_object_mut()
            && let Some(spec_map) = pm_spec.as_object()
        {
            for (k, v) in spec_map {
                map.insert(k.clone(), v.clone());
            }
        }
    }

    let intent = stripe_post(secret_key, "/v1/payment_intents", &create_params).await?;
    crate::support::LogHelper::send_log(
        "Response Order Stripe",
        &intent,
        Some(project.id),
        "response_order_stripe",
        "SYSTEM",
    )
    .await;
    let client_secret = intent
        .get("client_secret")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned);
    let intent_status = intent
        .get("status")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_owned();

    let mut order = order;
    laravel::model::update!(order {
        response: Some(intent.to_string()),
        url: client_secret.clone(),
        value: None::<String>,
        payment_repository_id: Some(repository.id.clone()),
    })
    .await?;

    OrderService::log_history(
        &order,
        OrderStatus::Pending,
        "ORDER_CREATE_STRIPE",
        Some("Order created with status PENDING (Direct Card Flow)"),
        Some(&params),
        None,
    )
    .await?;

    if card_provided_at_create && intent_status == "succeeded" {
        laravel::model::update!(order {
            status: Some(OrderStatus::Success),
            payment_method: Some(String::from("card")),
        })
        .await?;
        let cb_params = serde_json::json!({
            "merchantOrderId": order.merchant_order_id(),
            "paymentCode": "card",
            "resultCode": "00",
        });
        let _ = crate::jobs::SendMerchantCallback {
            token: project.value.clone(),
            params: cb_params,
            url_callback: project.callback.clone(),
        }
        .dispatch()
        .await;
    }

    let mut response = serde_json::json!({
        "reference": reference,
        "merchantOrderId": request.merchant_order_id,
        "status": intent_status,
        "data": intent,
    });
    if let Some(client_secret) = client_secret {
        response["client_secret"] = serde_json::json!(client_secret);
    }

    Ok((order, response))
}

/// POST a form-encoded body to the Stripe API.
async fn stripe_post(
    secret_key: &str,
    path: &str,
    params: &serde_json::Value,
) -> Result<serde_json::Value, GatewayError> {
    let form = flatten_form(params, "");
    let body = form
        .iter()
        .map(|(key, value)| format!("{}={}", url::form_urlencoded::byte_serialize(key.as_bytes()).collect::<String>(), url::form_urlencoded::byte_serialize(value.as_bytes()).collect::<String>()))
        .collect::<Vec<_>>()
        .join("&");

    let response = laravel::http::client::post(format!("https://api.stripe.com{path}"))
        .header("Authorization", format!("Bearer {secret_key}"))
        .header("Accept", "application/json")
        .header("Content-Type", "application/x-www-form-urlencoded")
        .body(body, "application/x-www-form-urlencoded")
        .send()
        .await
        .map_err(|error| GatewayError::new(format!("Stripe request failed: {error}")))?;

    let decoded: serde_json::Value = serde_json::from_str(&response.text())
        .map_err(|_| GatewayError::new("Stripe returned an invalid response"))?;

    if !response.successful() {
        let error_type = decoded.pointer("/error/type").and_then(serde_json::Value::as_str);
        let message = decoded
            .pointer("/error/message")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("Stripe rejected the request");

        let code = if error_type == Some("card_error") { 402 } else { 400 };
        return Err(GatewayError::with_code(format!("Stripe error: {message}"), code));
    }

    Ok(decoded)
}

fn has_raw_card_data(payload: &serde_json::Value) -> bool {
    let has_non_empty = |v: Option<&serde_json::Value>| {
        v.is_some_and(|val| match val {
            serde_json::Value::String(s) => !s.trim().is_empty(),
            serde_json::Value::Null => false,
            _ => true,
        })
    };

    has_non_empty(payload.get("card_number"))
        || has_non_empty(payload.get("cardNumber"))
        || has_non_empty(payload.get("number"))
        || has_non_empty(payload.pointer("/stripe/card_number"))
        || has_non_empty(payload.pointer("/stripe/card/number"))
        || has_non_empty(payload.pointer("/stripe/card/card_number"))
        || has_non_empty(payload.pointer("/card/number"))
        || has_non_empty(payload.pointer("/card/card_number"))
}

fn extract_card_token(payload: &serde_json::Value) -> Option<String> {
    let candidates = [
        stripe_param(payload, "token"),
        stripe_param(payload, "card_token"),
        payload.get("tok").cloned(),
        payload.pointer("/stripe/card/token").cloned(),
        payload.pointer("/card/token").cloned(),
    ];
    for value in candidates.into_iter().flatten() {
        if let Some(token) = value.as_str().map(str::trim)
            && token.starts_with("tok_")
        {
            return Some(token.to_owned());
        }
    }
    None
}

async fn create_payment_method_from_token(
    secret_key: &str,
    token_id: &str,
    payload: &serde_json::Value,
) -> Result<String, GatewayError> {
    let mut billing = serde_json::Map::new();
    let name = payload
        .get("card_holder_name")
        .or_else(|| payload.get("name"))
        .or_else(|| payload.get("firstName"))
        .and_then(serde_json::Value::as_str);
    if let Some(name) = name.filter(|s| !s.is_empty()) {
        billing.insert("name".into(), serde_json::json!(name));
    }
    if let Some(email) = payload.get("email").and_then(serde_json::Value::as_str).filter(|s| !s.is_empty()) {
        billing.insert("email".into(), serde_json::json!(email));
    }
    if let Some(phone) = payload.get("phone").and_then(serde_json::Value::as_str).filter(|s| !s.is_empty()) {
        billing.insert("phone".into(), serde_json::json!(phone));
    }
    let mut address = serde_json::Map::new();
    for field in ["line1", "line2", "city", "state", "postal_code", "country"] {
        let val = payload
            .get(format!("address_{field}"))
            .or_else(|| payload.pointer(&format!("/address/{field}")))
            .and_then(serde_json::Value::as_str);
        if let Some(val) = val.filter(|s| !s.is_empty()) {
            address.insert(field.into(), serde_json::json!(val));
        }
    }
    if !address.is_empty() {
        billing.insert("address".into(), serde_json::Value::Object(address));
    }

    let mut params = serde_json::json!({
        "type": "card",
        "card": {"token": token_id},
    });
    if !billing.is_empty() {
        params["billing_details"] = serde_json::Value::Object(billing);
    }

    let pm = stripe_post(secret_key, "/v1/payment_methods", &params).await?;
    pm.get("id")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| GatewayError::new("Stripe PaymentMethod creation did not return an id"))
}

/// Normalize `pm_`, `tok_`, or raw card fields into a Stripe confirm spec.
async fn build_payment_method_spec(
    secret_key: &str,
    payload: &serde_json::Value,
) -> Result<serde_json::Value, GatewayError> {
    let pm = payload
        .get("payment_method")
        .or_else(|| payload.get("paymentMethod"))
        .or_else(|| payload.get("payment_method_id"))
        .or_else(|| payload.get("pm_id"))
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .unwrap_or_default();

    if pm.starts_with("pm_") {
        return Ok(serde_json::json!(pm));
    }
    if pm.starts_with("tok_") {
        let pm_id = create_payment_method_from_token(secret_key, pm, payload).await?;
        return Ok(serde_json::json!(pm_id));
    }
    if has_raw_card_data(payload) {
        let card = payload.pointer("/stripe/card").or_else(|| payload.get("card"));
        let lookup_card = |keys: &[&str]| -> Option<serde_json::Value> {
            for key in keys {
                if let Some(v) = payload.get(*key) {
                    return Some(v.clone());
                }
                if let Some(v) = card.and_then(|c| c.get(*key)) {
                    return Some(v.clone());
                }
            }
            None
        };
        let number = lookup_card(&["card_number", "cardNumber", "number"]);
        let exp_month = lookup_card(&["card_exp_month", "cardExpMonth", "exp_month", "expiryMonth"]);
        let exp_year = lookup_card(&["card_exp_year", "cardExpYear", "exp_year", "expiryYear"]);
        let cvc = lookup_card(&["card_cvc", "cardCvc", "cvc", "cvv"]);

        let (Some(number), Some(exp_month), Some(exp_year), Some(cvc)) =
            (number, exp_month, exp_year, cvc)
        else {
            return Err(GatewayError::new("Incomplete card data for server-side tokenization."));
        };

        let mut token_card = serde_json::json!({
            "card": {
                "number": number,
                "exp_month": exp_month,
                "exp_year": exp_year,
                "cvc": cvc,
            }
        });
        if let Some(name) = payload
            .get("card_holder_name")
            .or_else(|| payload.get("name"))
            .or_else(|| payload.get("firstName"))
            .and_then(serde_json::Value::as_str)
            .filter(|s| !s.is_empty())
        {
            token_card["card"]["name"] = serde_json::json!(name);
        }

        let token = stripe_post(secret_key, "/v1/tokens", &token_card).await?;
        let token_id = token
            .get("id")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| GatewayError::new("Stripe token creation did not return an id"))?;
        let pm_id = create_payment_method_from_token(secret_key, token_id, payload).await?;
        return Ok(serde_json::json!(pm_id));
    }
    if let Some(token_id) = extract_card_token(payload) {
        let pm_id = create_payment_method_from_token(secret_key, &token_id, payload).await?;
        return Ok(serde_json::json!(pm_id));
    }

    Err(GatewayError::new(
        "Provide payment_method (pm_xxx), token (tok_visa etc), or card details (card_number + exp + cvc)",
    ))
}

/// Flatten nested JSON into Stripe's `a[b][0][c]` form fields.
fn flatten_form(value: &serde_json::Value, prefix: &str) -> Vec<(String, String)> {
    let mut fields = Vec::new();

    match value {
        serde_json::Value::Object(map) => {
            for (key, item) in map {
                let name = if prefix.is_empty() {
                    key.clone()
                } else {
                    format!("{prefix}[{key}]")
                };
                fields.extend(flatten_form(item, &name));
            }
        }
        serde_json::Value::Array(items) => {
            for (index, item) in items.iter().enumerate() {
                fields.extend(flatten_form(item, &format!("{prefix}[{index}]")));
            }
        }
        serde_json::Value::String(text) => fields.push((prefix.to_owned(), text.clone())),
        serde_json::Value::Number(number) => fields.push((prefix.to_owned(), number.to_string())),
        serde_json::Value::Bool(flag) => fields.push((prefix.to_owned(), if *flag { "true".into() } else { "false".into() })),
        serde_json::Value::Null => {}
    }

    fields
}

/// `StripeService::confirmCardPayment`: confirm a PaymentIntent created by the
/// direct flow.
///
/// The card is given as a `pm_` payment method, a `tok_` token, or raw card
/// fields. Raw card data is sent to Stripe as-is; production accounts rarely
/// accept it, and Stripe.js on the client is the recommended source of tokens.
pub async fn confirm_card_payment(
    project: &Project,
    request: &OrderRequest,
    payload: &serde_json::Value,
) -> Result<serde_json::Value, GatewayError> {
    let repository = PaymentRepositoryService::resolve(
        "stripe",
        Some(request.mode),
        request.payment_repository_id.as_deref(),
    )
    .await?
    .ok_or_else(|| GatewayError::new("Payment Repository Not Found"))?;

    let secret_key = repository.credential_str("stripe_secretkey").unwrap_or_default().to_owned();
    if secret_key.is_empty() {
        return Err(GatewayError::new("Stripe Secret Key Not Configured"));
    }

    let reference = payload
        .get("reference")
        .and_then(serde_json::Value::as_str)
        .filter(|reference| !reference.is_empty())
        .map(str::to_owned)
        .or_else(|| {
            (!request.merchant_order_id.is_empty())
                .then(|| format!("{}-{}", project.r#type, request.merchant_order_id))
        })
        .ok_or_else(|| GatewayError::new("reference or merchantOrderId is required"))?;

    let Some(mut order) = crate::services::OrderService::latest_by_id(&reference).await? else {
        return Err(GatewayError::new("Order not found"));
    };

    if reference.split('-').next().unwrap_or_default() != project.r#type {
        return Err(GatewayError::new("Order project type does not match"));
    }

    let stored: serde_json::Value = order
        .response
        .as_deref()
        .and_then(|raw| serde_json::from_str(raw).ok())
        .unwrap_or(serde_json::Value::Null);
    if stored.get("object").and_then(serde_json::Value::as_str) != Some("payment_intent") {
        return Err(GatewayError::new(
            "This order was not created for direct card confirmation. Send \"flow\": \"direct\" on /order/create to use the credit card direct flow + confirm.",
        ));
    }

    let Some(payment_intent_id) = stored.get("id").and_then(serde_json::Value::as_str).map(str::to_owned) else {
        return Err(GatewayError::new("PaymentIntent ID missing from order response"));
    };

    let payment_method = payload
        .get("payment_method")
        .or_else(|| payload.get("paymentMethod"))
        .or_else(|| payload.get("payment_method_id"))
        .or_else(|| payload.get("pm_id"))
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .unwrap_or_default();
    let has_token = payment_method.starts_with("pm_")
        || payment_method.starts_with("tok_")
        || extract_card_token(payload).is_some();

    if !has_token && !has_raw_card_data(payload) {
        return Err(GatewayError::new(
            "Provide payment_method (pm_xxx), token (tok_visa etc), or card details (card_number + exp + cvc)",
        ));
    }

    crate::support::LogHelper::send_log(
        "Request Confirm Stripe Card",
        &serde_json::json!({"reference": reference}),
        Some(project.id),
        "request_confirm_stripe",
        "SYSTEM",
    )
    .await;

    let pm_spec = build_payment_method_spec(&secret_key, payload).await?;
    let confirm_payload = if let Some(pm_id) = pm_spec.as_str() {
        serde_json::json!({"payment_method": pm_id})
    } else {
        pm_spec
    };

    let confirmed = stripe_post(
        &secret_key,
        &format!("/v1/payment_intents/{payment_intent_id}/confirm"),
        &confirm_payload,
    )
    .await?;

    crate::support::LogHelper::send_log(
        "Response Confirm Stripe Card",
        &confirmed,
        Some(project.id),
        "response_confirm_stripe",
        "SYSTEM",
    )
    .await;

    let confirmed_status = confirmed
        .get("status")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let new_status = map_payment_intent_status(&confirmed_status);
    let previous_status = order.status;

    laravel::model::update!(order {
        response: Some(confirmed.to_string()),
        payment_method: Some(String::from("card")),
        status: new_status,
    })
    .await?;

    OrderService::log_history(
        &order,
        new_status,
        "DIRECT_CARD_CONFIRM",
        Some(&format!("Stripe PaymentIntent confirmed: {confirmed_status}")),
        Some(&confirmed),
        previous_status,
    )
    .await?;

    if confirmed_status == "succeeded" {
        let params = serde_json::json!({
            "merchantOrderId": order.merchant_order_id(),
            "reference": order.reference,
            "paymentCode": "card",
            "amount": order.amount.to_f64().unwrap_or(0.0),
            "status": crate::enums::OrderStatus::Success.as_str(),
            "resultCode": "00",
        });
        // The PHP job retries a failed delivery; a direct send would drop it.
        let _ = crate::jobs::SendMerchantCallback {
            token: project.value.clone(),
            params,
            url_callback: project.callback.clone(),
        }
        .dispatch()
        .await;
    }

    Ok(serde_json::json!({
        "message": "Stripe card confirmation processed",
        "reference": reference,
        "status": confirmed_status,
        "data": confirmed,
    }))
}

/// `mapStripePiStatusToOrder`: a PaymentIntent status as an order status.
pub fn map_payment_intent_status(status: &str) -> crate::enums::OrderStatus {
    use crate::enums::OrderStatus;

    match status {
        "succeeded" => OrderStatus::Success,
        "canceled" => OrderStatus::Expired,
        "requires_payment_method" | "requires_confirmation" | "requires_action" | "processing" => OrderStatus::Pending,
        _ => OrderStatus::Failed,
    }
}
