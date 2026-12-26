//! The Paprika SNAP client (`PaprikaService`'s signing helpers).
//!
//! Paprika speaks SNAP 1.0.2: a B2B access token is obtained with an RSA
//! signature, and every business call is signed with HMAC-SHA512 over
//! `{METHOD}:{path}:{token}:{sha256(body)}:{timestamp}`.

use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256, Sha512};

use crate::models::PaymentRepository;
use crate::services::GatewayError;

type HmacSha512 = Hmac<Sha512>;

/// The generated SNAP headers of a request.
#[derive(Debug, Clone)]
pub struct SnapHeaders {
    pub client_key: String,
    pub timestamp: String,
    pub signature: String,
    pub access_token: String,
}

/// Sign a request body, as `signBySymmetricSignature`.
pub fn sign(
    repository: &PaymentRepository,
    access_token: &str,
    http_method: &str,
    endpoint: &str,
    request_body: &str,
    timestamp: &str,
) -> Result<SnapHeaders, GatewayError> {
    let client_key = repository
        .credential_str("api_key_paprika")
        .or_else(|| repository.credential_str("api_client"))
        .unwrap_or_default()
        .to_owned();
    let client_secret = repository
        .credential_str("api_secret_paprika")
        .or_else(|| repository.credential_str("api_secret"))
        .unwrap_or_default();

    if client_secret.is_empty() {
        return Err(GatewayError::new("Paprika API secret is not configured"));
    }

    let body_hash = hex::encode(Sha256::digest(request_body.as_bytes()));
    let string_to_sign = format!(
        "{}:{endpoint}:{access_token}:{body_hash}:{timestamp}",
        http_method.to_uppercase()
    );

    let mut mac = <HmacSha512 as hmac::digest::KeyInit>::new_from_slice(client_secret.as_bytes())
        .map_err(|_| GatewayError::new("Paprika API secret is invalid"))?;
    mac.update(string_to_sign.as_bytes());

    use base64::Engine as _;
    let signature = base64::engine::general_purpose::STANDARD.encode(mac.finalize().into_bytes());

    Ok(SnapHeaders {
        client_key,
        timestamp: timestamp.to_owned(),
        signature,
        access_token: access_token.to_owned(),
    })
}

/// `X-EXTERNAL-ID`, as `dailyUnique`: an HMAC of the reference and today's date
/// rendered as zero-padded decimal triples.
pub fn daily_unique(param: &str, length: usize) -> String {
    let date = laravel::now().strftime("%Y-%m-%d").to_string();
    let secret = laravel::config()
        .section::<crate::config::services::Services>()
        .app_key
        .clone()
        .unwrap_or_default();

    let hash = hmac_hex(secret.as_bytes(), format!("{param}|{date}").as_bytes());

    let mut numeric = String::new();
    for chunk in hash.as_bytes().chunks(2) {
        let hex = std::str::from_utf8(chunk).unwrap_or_default();
        let value = u8::from_str_radix(hex, 16).unwrap_or(0);
        numeric.push_str(&format!("{value:03}"));
    }

    numeric.truncate(length.min(36));

    numeric
}

/// Obtain a B2B access token, as `getB2BToken`.
pub async fn b2b_access_token(repository: &PaymentRepository) -> Result<String, GatewayError> {
    let base_url = repository
        .credential_str("base_url")
        .unwrap_or_default()
        .trim_end_matches('/')
        .to_owned();

    let client_key = repository
        .credential_str("api_key_paprika")
        .or_else(|| repository.credential_str("api_client"))
        .unwrap_or_default()
        .to_owned();
    let private_key = repository.credential_str("private_key").unwrap_or_default();

    let timestamp = laravel::now().strftime("%Y-%m-%dT%H:%M:%S%:z").to_string();
    let signature = crate::support::signature::paprika_asymmetric(
        &format!("{client_key}|{timestamp}"),
        private_key,
    )
    .map_err(|error| GatewayError::new(error.to_string()))?;

    let token_url = format!("{base_url}/api/snap/v1.0/access-token/b2b");
    let response = laravel::http::client::post(&token_url)
        .header("Content-Type", "application/json")
        .header("X-CLIENT-KEY", &client_key)
        .header("X-TIMESTAMP", &timestamp)
        .header("X-SIGNATURE", &signature)
        .json(serde_json::json!({"grantType": "client_credentials"}))
        .send()
        .await
        .map_err(|error| GatewayError::new(format!("Paprika token request failed: {error}")))?;

    let raw_response = response.text().to_string();
    let decoded: serde_json::Value = serde_json::from_str(&raw_response)
        .map_err(|_| GatewayError::new("Paprika token response is invalid"))?;

    let Some(access_token) = decoded
        .get("accessToken")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned)
    else {
        crate::support::LogHelper::send_log(
            "Paprika B2B Token Failed",
            &serde_json::json!({
                "url": token_url,
                "headers": {
                    "Content-Type": "application/json",
                    "X-CLIENT-KEY": client_key,
                    "X-TIMESTAMP": timestamp,
                    "X-SIGNATURE": signature,
                },
                "response": decoded,
            }),
            None,
            "paprika_b2b_token_failed",
            "SYSTEM",
        )
        .await;
        return Err(GatewayError::new("access token is fail to generate"));
    };

    crate::support::LogHelper::send_log(
        "Paprika B2B Access Token Issued",
        &serde_json::json!({
            "clientKey": client_key,
            "response": decoded,
        }),
        None,
        "paprika_b2b_token_issued",
        "SYSTEM",
    )
    .await;

    Ok(access_token)
}

/// Hex HMAC-SHA256.
fn hmac_hex(key: &[u8], message: &[u8]) -> String {
    let mut mac = <Hmac<Sha256> as hmac::digest::KeyInit>::new_from_slice(key).expect("HMAC accepts any key");
    mac.update(message);

    hex::encode(mac.finalize().into_bytes())
}
