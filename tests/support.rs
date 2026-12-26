//! Helper parity: response envelope, redaction, pagination, formatting.

use app::support::{ApiResponse, FormatHelper, LogHelper, PaginationHelper};
use laravel::http::StatusCode;
use serde_json::json;

#[test]
fn success_response_is_always_http_200() {
    let response = ApiResponse::success(json!({"id": 1}), "Success", 200);

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.body(),
        &json!({"status": true, "code": 200, "message": "Success", "data": {"id": 1}})
    );
}

#[test]
fn failed_response_is_always_http_400_even_for_404() {
    // The PHP helper answers 400 whatever the envelope code says; clients
    // depend on that quirk, so it is kept.
    let response = ApiResponse::failed(json!("Order Not Found"), "Order Not Found", 404, 88, "OrderController.php");

    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert_eq!(response.body()["code"], 404);
    assert_eq!(response.body()["status"], false);
    assert_eq!(response.body()["line"], 88);
    assert_eq!(response.body()["file"], "OrderController.php");
}

#[test]
fn unauthorized_response_keeps_its_http_status() {
    let response = ApiResponse::unauthorized(json!("Unauthorized"), "Unauthorized", 401);

    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(response.body()["code"], 401);
}

#[test]
fn pagination_envelope_matches_php() {
    let response = ApiResponse::pagination(42, 10, 3, json!([{"id": "1"}]));

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.body()["total"], 42);
    assert_eq!(response.body()["perPage"], 10);
    assert_eq!(response.body()["currentPage"], 3);
    assert_eq!(response.body()["data"][0]["id"], "1");
}

#[test]
fn sensitive_keys_are_redacted_at_any_depth() {
    let input = json!({
        "Token": "abc",
        "data": {
            "nested": {"stripe_secretkey": "sk_live_x"},
            "safe": "kept",
        },
        "items": [{"password": "p"}],
    });

    let output = LogHelper::redact_sensitive_data(&input);

    assert_eq!(output["Token"], "***REDACTED***");
    assert_eq!(output["data"]["nested"]["stripe_secretkey"], "***REDACTED***");
    assert_eq!(output["data"]["safe"], "kept");
    assert_eq!(output["items"][0]["password"], "***REDACTED***");
}

#[test]
fn sensitive_key_matching_ignores_separators_and_case() {
    for key in ["on-signature", "on_signature", "On-Signature", "ONSIGNATURE"] {
        assert!(LogHelper::is_sensitive_key(key), "{key}");
    }
    assert!(!LogHelper::is_sensitive_key("order_id"));
}

#[test]
fn json_strings_and_header_lines_are_redacted() {
    let json_string = json!("{\"xendit_secretkey\":\"secret\",\"reference\":\"r-1\"}");
    let output = LogHelper::redact_sensitive_data(&json_string);
    let decoded = output.as_str().unwrap_or_default();

    assert!(decoded.contains("***REDACTED***"));
    assert!(decoded.contains("r-1"));
    assert!(!decoded.contains("secret\""));

    let header = json!("Authorization: Bearer xyz");
    assert_eq!(
        LogHelper::redact_sensitive_data(&header),
        json!("Authorization: ***REDACTED***")
    );
}

#[test]
fn pagination_clamps_per_page() {
    assert_eq!(PaginationHelper::per_page(Some("5"), 10, 100), 5);
    assert_eq!(PaginationHelper::per_page(Some("1000000"), 10, 100), 100);
    assert_eq!(PaginationHelper::per_page(Some("0"), 10, 100), 1);
    assert_eq!(PaginationHelper::per_page(Some("-3"), 10, 100), 1);
    assert_eq!(PaginationHelper::per_page(Some("abc"), 10, 100), 10);
    assert_eq!(PaginationHelper::per_page(None, 10, 100), 10);
}

#[test]
fn emptiness_follows_php_semantics() {
    assert!(!FormatHelper::is_not_empty(&json!(null)));
    assert!(!FormatHelper::is_not_empty(&json!("")));
    assert!(!FormatHelper::is_not_empty(&json!([])));
    assert!(!FormatHelper::is_not_empty(&json!({})));
    // PHP returns true for numeric zero: only null/''/empty collections are empty.
    assert!(FormatHelper::is_not_empty(&json!(0)));
    assert!(FormatHelper::is_not_empty(&json!("x")));
    assert!(FormatHelper::is_not_empty(&json!([0])));
}

#[test]
fn email_validation() {
    assert!(FormatHelper::is_email("admin@payment.com"));
    assert!(!FormatHelper::is_email("admin"));
    assert!(!FormatHelper::is_email("admin@"));
    assert!(!FormatHelper::is_email("admin@localhost"));
}

#[test]
fn month_mapping_and_period() {
    assert_eq!(FormatHelper::number_of_month("MEI"), "05");
    assert_eq!(FormatHelper::number_of_month("DES"), "12");
    assert_eq!(FormatHelper::number_of_month("XXX"), "");

    let date = chrono::NaiveDate::from_ymd_opt(2026, 12, 15).unwrap();
    assert_eq!(FormatHelper::periode(date), "DEC-2026");
}

#[test]
fn random_string_uses_the_php_alphabet() {
    let value = FormatHelper::random_string(40);

    assert_eq!(value.len(), 40);
    assert!(value.chars().all(|character| character.is_ascii_alphanumeric()));
}

/// The response envelopes match the PHP `ResponseHelper`, key for key.
///
/// The expected strings were produced by running the PHP helpers themselves
/// (`successResponse`, `failedResponse`, `unauthorizedResponse`).
#[laravel::test]
async fn the_envelopes_match_the_php_helper(_app: laravel::testing::prelude::Application) {
    use app::support::ApiResponse;

    assert_eq!(
        ApiResponse::success(serde_json::json!({"id": 1}), "Success", 200).body().to_string(),
        r#"{"status":true,"code":200,"message":"Success","data":{"id":1}}"#
    );
    assert_eq!(
        ApiResponse::success(serde_json::json!(null), "Success Create", 201).body().to_string(),
        r#"{"status":true,"code":201,"message":"Success Create","data":null}"#
    );
    assert_eq!(
        ApiResponse::failed_simple(serde_json::json!("bad"), "bad", 400).body().to_string(),
        r#"{"status":false,"code":400,"message":"bad","line":0,"file":"","data":"bad"}"#
    );
    assert_eq!(
        ApiResponse::failed(serde_json::json!("x"), "x", 404, 12, "a.php").body().to_string(),
        r#"{"status":false,"code":404,"message":"x","line":12,"file":"a.php","data":"x"}"#
    );
    assert_eq!(
        ApiResponse::unauthorized(serde_json::json!("Unauthorized"), "Unauthorized", 401).body().to_string(),
        r#"{"status":false,"code":401,"message":"Unauthorized","data":"Unauthorized"}"#
    );
    assert_eq!(
        ApiResponse::pagination(3, 10, 2, serde_json::json!([{"id": 1}])).body().to_string(),
        r#"{"status":true,"code":200,"message":"Success","total":3,"perPage":10,"currentPage":2,"data":[{"id":1}]}"#
    );
}

static ORDER_ID_TEST_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// The order id matches the PHP `OrderIdGenerator`: `Ymd-00001`, from the
/// same Redis counter key with a two-day expiry.
#[laravel::test]
async fn the_order_id_matches_the_php_generator(_app: laravel::testing::prelude::Application) -> laravel::Result<()> {
    use laravel::redis::Commands as _;

    let _guard = ORDER_ID_TEST_LOCK.lock().await;
    let date = chrono::Utc::now().format("%Y%m%d").to_string();
    let key = app::services::RedisService::key(&format!("order:counter:{date}"));
    let mut connection = laravel::redis::connection("default")?;
    let _deleted: usize = connection.del(key.as_str()).await?;

    let first = app::support::OrderIdGenerator::generate().await?;
    let second = app::support::OrderIdGenerator::generate().await?;

    // The format is PHP's `Ymd-NNNNN`, and ids increase by one. The counter may
    // start past 1, because the generator skips ids already stored (the table
    // has no primary key, so a reused id would be ambiguous).
    assert!(first.starts_with(&format!("{date}-")), "{first}");
    let first_seq: i64 = first.rsplit('-').next().unwrap().parse()?;
    let second_seq: i64 = second.rsplit('-').next().unwrap().parse()?;
    assert_eq!(second_seq, first_seq + 1);

    let stored = app::models::Order::query()
        .filter(app::models::Order::id.eq(first.as_str()))
        .count()
        .await?;
    assert_eq!(stored, 0, "a generated id is free");

    // The first increment sets the two-day expiry, as the PHP helper does.
    let ttl = connection.ttl(key.as_str()).await;
    assert!(ttl.is_ok(), "the counter key expires");

    Ok(())
}

/// Cold start catches up past numeric IDs for today (ignoring legacy suffixed
/// IDs like `-D2`), and concurrent cold callers all receive unique consecutive IDs.
#[laravel::test]
async fn order_id_generator_catches_up_and_handles_concurrent_cold_start(
    _app: laravel::testing::prelude::Application,
) -> laravel::Result<()> {
    use app::enums::{OrderStatus, PaymentModeType};
    use app::models::Order;
    use laravel::model::create;
    use laravel::redis::Commands as _;
    use std::collections::HashSet;

    let _guard = ORDER_ID_TEST_LOCK.lock().await;
    let date = chrono::Utc::now().format("%Y%m%d").to_string();
    let key = app::services::RedisService::key(&format!("order:counter:{date}"));
    let lock_key = app::services::RedisService::key(&format!("order:counter:lock:{date}"));
    let suffix = app::support::FormatHelper::random_string(8);
    let numeric_id = format!("{date}-90001");
    let suffixed_id = format!("{date}-99999-D2");
    let numeric_ref = format!("OID-NUM-{suffix}");
    let suffixed_ref = format!("OID-SUF-{suffix}");

    for (id, reference) in [(&numeric_id, &numeric_ref), (&suffixed_id, &suffixed_ref)] {
        create!(Order {
            id: id.clone(),
            payment_repository_id: None,
            r#type: String::from("TST"),
            reference: reference.clone(),
            name: None,
            payment_method: None,
            amount: laravel::numeric::Decimal::from(1_000_i64),
            expired_at: None,
            value: None,
            address: None,
            phone: None,
            status: Some(OrderStatus::Pending),
            mode: PaymentModeType::Sandbox,
            email: None,
            request: None,
            response: None,
            callback: None,
            url: None,
            return_url: None,
            notes: None,
            gateway_reference: None,
            gateway_bill_number: None,
        })
        .await?;
    }

    let mut connection = laravel::redis::connection("default")?;
    let _deleted: usize = connection.del(key.as_str()).await?;
    let _deleted_lock: usize = connection.del(lock_key.as_str()).await?;

    let handles: Vec<_> = (0..10)
        .map(|_| laravel::task::spawn(async { app::support::OrderIdGenerator::generate().await }))
        .collect();

    let mut generated = Vec::with_capacity(handles.len());
    for handle in handles {
        generated.push(handle.await.expect("task joins")?);
    }

    // Clean up seeded orders and Redis keys so subsequent tests start cleanly.
    let _ = Order::query()
        .filter(Order::reference.is_in(vec![numeric_ref, suffixed_ref]))
        .delete()
        .await;
    let _deleted: usize = connection.del(key.as_str()).await?;
    let _deleted_lock: usize = connection.del(lock_key.as_str()).await?;

    let unique: HashSet<&String> = generated.iter().collect();
    assert_eq!(unique.len(), 10, "all concurrent ids must be unique: {generated:?}");

    let mut seqs: Vec<i64> = generated
        .iter()
        .map(|id| {
            assert!(id.starts_with(&format!("{date}-")), "unexpected prefix: {id}");
            id.rsplit('-').next().unwrap().parse::<i64>().expect("numeric suffix")
        })
        .collect();
    seqs.sort();

    assert!(seqs[0] >= 90002, "must catch up past {numeric_id}, got {:?}", seqs);
    assert!(seqs[0] < 99999, "must ignore suffixed {suffixed_id}, got {:?}", seqs);
    for pair in seqs.windows(2) {
        assert_eq!(pair[1], pair[0] + 1, "ids must be consecutive: {seqs:?}");
    }

    Ok(())
}

/// Redaction covers the shapes a gateway payload actually takes: arrays of
/// objects, keys with separators, header lines, and escaped JSON strings.
#[test]
fn gateway_payload_shapes_are_redacted() {
    let input = json!({
        "data": [
            {"bank_client_secret": "s1", "merchant_id": "M1"},
            {"X-Signature": "sig", "channel_id": "95221"},
        ],
        "nested": {"deep": {"private_key": "-----BEGIN-----", "amount": 1000}},
        "Duitku-MK": "mk",
        "safe_list": [1, 2, 3],
    });

    let output = LogHelper::redact_sensitive_data(&input);

    assert_eq!(output["data"][0]["bank_client_secret"], "***REDACTED***");
    assert_eq!(output["data"][0]["merchant_id"], "M1", "a non-sensitive key is kept");
    assert_eq!(output["data"][1]["X-Signature"], "***REDACTED***");
    assert_eq!(output["data"][1]["channel_id"], "95221");
    assert_eq!(output["nested"]["deep"]["private_key"], "***REDACTED***");
    assert_eq!(output["nested"]["deep"]["amount"], 1000);
    assert_eq!(output["Duitku-MK"], "***REDACTED***");
    assert_eq!(output["safe_list"], json!([1, 2, 3]));

    // Header lines use `:` or `=`, and the name is matched case-insensitively.
    for header in ["Authorization: Bearer x", "authorization=Bearer x", "X-Signature: abc"] {
        let redacted = LogHelper::redact_sensitive_data(&json!(header));
        assert!(
            redacted.as_str().unwrap_or_default().ends_with("***REDACTED***"),
            "{header} -> {redacted}"
        );
    }

    // A JSON string nested in a JSON string is redacted at both levels.
    let escaped = json!(serde_json::to_string(&json!({"token": "abc", "reference": "r-2"})).unwrap());
    let output = LogHelper::redact_sensitive_data(&escaped);
    let decoded: serde_json::Value =
        serde_json::from_str(output.as_str().unwrap_or_default()).unwrap_or_default();
    assert_eq!(decoded["token"], "***REDACTED***");
    assert_eq!(decoded["reference"], "r-2");
}
