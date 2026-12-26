//! UAT tools for Bank AGI (`/api/uat/*`).
//!
//! Run with `--test-threads=1`: the HTTP fake is process-wide, so tests that
//! fake the same bank URLs must not overlap.

use crate::common;

use app::enums::{AccessResource, AccessScope, PaymentModeType, UserRole};
use app::models::{AccessRole, AccessRolePermission, PaymentGateway, PaymentRepository, User};
use laravel::model::create;
use laravel::testing::prelude::*;
use serde_json::json;

async fn uat_user_token(_app: &Application) -> laravel::Result<String> {
    let role = create!(AccessRole {
        name: String::from("UAT"),
        key: format!("uat-{}", app::support::FormatHelper::random_string(8)),
        description: None,
        is_active: true,
    })
    .await?;
    create!(AccessRolePermission {
        access_role_id: role.id,
        resource: AccessResource::Uat,
        scope: AccessScope::All,
        can_write: true,
    })
    .await?;
    // UAT tools list and open repositories, so the tester also needs the
    // repository grant (the PHP access service returns an empty list without it).
    create!(AccessRolePermission {
        access_role_id: role.id,
        resource: AccessResource::Repository,
        scope: AccessScope::All,
        can_write: false,
    })
    .await?;

    let hash = laravel::hash::make("password").await?;
    let user = create!(User {
        name: String::from("UAT"),
        email: format!("uat-{}@example.test", app::support::FormatHelper::random_string(8)),
        email_verified_at: None,
        password: String::from(hash.as_str()),
        role: UserRole::User,
        access_role_id: Some(role.id),
        remember_token: None,
    })
    .await?;
    let (token, _) = app::services::TokenService::issue_backoffice_token(&user, 60).await?;

    Ok(token)
}

async fn agi_repository() -> laravel::Result<PaymentRepository> {
    // The B2B handshake signs with the bank's RSA key pair.
    let rsa = openssl::rsa::Rsa::generate(2048).expect("generate RSA key");
    let private = openssl::pkey::PKey::from_rsa(rsa).expect("private key");
    let private_pem = String::from_utf8(private.private_key_to_pem_pkcs8().expect("private pem")).expect("utf8");

    let gateway = create!(PaymentGateway {
        id: uuid::Uuid::new_v4().to_string(),
        key: String::from("bank_agi"),
        name: String::from("Bank AGI"),
        description: String::from("Bank AGI"),
    })
    .await?;

    create!(PaymentRepository {
        id: uuid::Uuid::new_v4().to_string(),
        payment_gateway_id: gateway.id,
        key: Some(format!("agi_{}", app::support::FormatHelper::random_string(8))),
        mode: PaymentModeType::Sandbox,
        value: json!({
            "base_url": "https://bagiapisandbox.ag.co.id",
            "channel_id": "95221",
            // Unique per run: the B2B token is cached per client id and
            // secret, so shared values would reuse another run's token.
            "bank_client_id": format!("client-{}", app::support::FormatHelper::random_string(10)),
            // The bank secret is Base64 (it keys the HMAC signature).
            "bank_client_secret": base64::Engine::encode(
                &base64::engine::general_purpose::STANDARD,
                app::support::FormatHelper::random_string(16),
            ),
            "merchant_id": "ID1026000004068",
            "merchant_user": "MERCHANT-USER",
            "private_key": private_pem,
            "client_key": "our-client-key",
        }),
    })
    .await
}

#[laravel::test]
async fn only_bank_agi_repositories_are_offered(_app: Application) -> laravel::Result<()> {
    let token = uat_user_token(&_app).await?;
    let repository = agi_repository().await?;

    let response = _app
        .get("/api/uat/gateways/bank_agi/repositories")
        .header("Authorization", format!("Bearer {token}"))
        .await;
    response.assert_ok();
    let body: serde_json::Value = response.json();
    let rows = body["data"].as_array().expect("a list");
    assert!(
        rows.iter().any(|row| row["id"] == json!(repository.id)),
        "the AGI repository is listed"
    );
    assert!(rows.iter().all(|row| row["gateway_name"] == json!("Bank AGI")));

    let rejected = _app
        .get("/api/uat/gateways/xendit/repositories")
        .header("Authorization", format!("Bearer {token}"))
        .await;
    rejected.assert_status(400);
    let body: serde_json::Value = rejected.json();
    assert_eq!(body["data"], json!("Unsupported UAT gateway"));

    Ok(())
}



#[laravel::test]
async fn a_qr_is_generated_then_queried(_app: Application) -> laravel::Result<()> {
    use laravel::http::client;

    common::reset_order_counter().await?;
    let token = uat_user_token(&_app).await?;
    let auth = format!("Bearer {token}");
    let repository = agi_repository().await?;

    let _lock = common::http_lock().await;
    let _http = client::fake()
        .with(
            "bagiapisandbox.ag.co.id/api/v1/bisnap/access-token",
            json!({"responseCode": "2007300", "accessToken": "agi-token", "expiresIn": "900"}),
        )
        .with(
            "bagiapisandbox.ag.co.id/snap/api/v1.0/qr/qr-mpm-generate",
            json!({
                "responseCode": "2001700",
                "referenceNo": "AGI-REF-UAT",
                "qrContent": "0002010102122667",
                "additionalInfo": {"billNumber": "BILL-UAT", "expiryTime": "31-12-2026 23:59:59"},
            }),
        )
        .with(
            "bagiapisandbox.ag.co.id/snap/api/v1.0/qr/qr-mpm-query",
            json!({"responseCode": "2001800", "originalReferenceNo": "AGI-REF-UAT"}),
        );

    let generated = _app
        .post("/api/uat/bank-agi/generate-qr")
        .header("Authorization", &auth)
        .json(json!({"repositoryId": repository.id, "amount": 15000, "expiryPeriod": 30}))
        .await;
    generated.assert_ok();
    let body: serde_json::Value = generated.json();
    assert_eq!(body["data"]["bill_number"], json!("BILL-UAT"));
    assert_eq!(body["data"]["qr_string"], json!("0002010102122667"));
    let reference = body["data"]["reference"].as_str().expect("a reference").to_owned();

    let queried = _app
        .post("/api/uat/bank-agi/query-status")
        .header("Authorization", &auth)
        .json(json!({"reference": reference}))
        .await;
    queried.assert_ok();
    let body: serde_json::Value = queried.json();
    assert_eq!(body["data"]["reference"], json!(reference));
    assert_eq!(body["data"]["bank_status"]["responseCode"], json!("2001800"));

    Ok(())
}

#[laravel::test]
async fn an_invalid_amount_is_rejected(_app: Application) -> laravel::Result<()> {
    let token = uat_user_token(&_app).await?;
    let repository = agi_repository().await?;

    for amount in [json!(0), json!(-5), json!("not a number")] {
        let response = _app
            .post("/api/uat/bank-agi/generate-qr")
            .header("Authorization", format!("Bearer {token}"))
            .json(json!({"repositoryId": repository.id, "amount": amount}))
            .await;
        response.assert_status(400);
        let body: serde_json::Value = response.json();
        assert_eq!(body["code"], json!(422));
    }

    Ok(())
}

#[laravel::test]
async fn an_unknown_probe_case_is_rejected(_app: Application) -> laravel::Result<()> {
    let token = uat_user_token(&_app).await?;
    let repository = agi_repository().await?;

    let response = _app
        .post("/api/uat/bank-agi/probe")
        .header("Authorization", format!("Bearer {token}"))
        .json(json!({"repositoryId": repository.id, "case": "nonsense"}))
        .await;

    response.assert_status(400);
    let body: serde_json::Value = response.json();
    assert_eq!(body["code"], json!(422));

    Ok(())
}

#[laravel::test]
async fn a_probe_reports_the_bank_answer(_app: Application) -> laravel::Result<()> {
    use laravel::http::client;

    let token = uat_user_token(&_app).await?;
    let repository = agi_repository().await?;

    let _lock = common::http_lock().await;
    let _http = client::fake()
        .with(
            "bagiapisandbox.ag.co.id/api/v1/bisnap/access-token",
            json!({"responseCode": "2007300", "accessToken": "agi-token", "expiresIn": "900"}),
        )
        .with(
            "bagiapisandbox.ag.co.id/snap/api/v1.0/qr/qr-mpm-generate",
            json!({"responseCode": "4017300", "responseMessage": "Unauthorized Signature"}),
        );

    let response = _app
        .post("/api/uat/bank-agi/probe")
        .header("Authorization", format!("Bearer {token}"))
        .json(json!({"repositoryId": repository.id, "case": "unauthorized_signature"}))
        .await;

    response.assert_ok();
    let body: serde_json::Value = response.json();
    assert_eq!(body["data"]["case"], json!("unauthorized_signature"));
    assert_eq!(body["data"]["response_code"], json!("4017300"));
    assert_eq!(body["data"]["response_message"], json!("Unauthorized Signature"));

    Ok(())
}

#[laravel::test]
async fn the_uat_routes_need_the_uat_resource(_app: Application) -> laravel::Result<()> {
    let hash = laravel::hash::make("password").await?;
    let user = create!(User {
        name: String::from("Plain"),
        email: format!("plain-{}@example.test", app::support::FormatHelper::random_string(8)),
        email_verified_at: None,
        password: String::from(hash.as_str()),
        role: UserRole::User,
        access_role_id: None,
        remember_token: None,
    })
    .await?;
    let (token, _) = app::services::TokenService::issue_backoffice_token(&user, 60).await?;

    _app.get("/api/uat/orders")
        .header("Authorization", format!("Bearer {token}"))
        .await
        .assert_forbidden();

    Ok(())
}

#[test]
fn amounts_are_formatted_like_the_php_helper() {
    use app::http::handlers::uat::format_amount;

    assert_eq!(format_amount(&json!("00100.5")), "100.50");
    assert_eq!(format_amount(&json!("+1000")), "1000.00");
    assert_eq!(format_amount(&json!(0)), "0.00");
    assert_eq!(format_amount(&json!("000")), "0.00");
}
