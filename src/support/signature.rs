//! Gateway signature algorithms, byte-compatible with the PHP services.
//!
//! Each function here has a parity test with a vector taken from the PHP
//! test suite or from the gateway's own documentation. A wrong byte means a
//! webhook is rejected, so these are the most sensitive functions in the port.

use base64::Engine as _;
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256, Sha512};

type HmacSha512 = Hmac<Sha512>;
type HmacSha256 = Hmac<Sha256>;

/// Error of a signature computation.
#[derive(Debug, thiserror::Error)]
pub enum SignatureError {
    #[error("invalid base64 secret")]
    InvalidBase64Secret,
    #[error("invalid private key: {0}")]
    InvalidPrivateKey(String),
    #[error("signing failed: {0}")]
    SigningFailed(String),
}

/// Duitku callback signature: `md5(merchantCode + amount + merchantOrderId + apiKey)`.
///
/// Compared case-insensitively, as the PHP app does with `strtolower` on both.
pub fn duitku_callback(merchant_code: &str, amount: &str, merchant_order_id: &str, api_key: &str) -> String {
    use md5::Digest as _;

    let input = format!("{merchant_code}{amount}{merchant_order_id}{api_key}");

    hex::encode(md5::Md5::digest(input.as_bytes()))
}

/// Midtrans notification signature: `sha512(order_id + status_code + gross_amount + server_key)`.
pub fn midtrans_notification(order_id: &str, status_code: &str, gross_amount: &str, server_key: &str) -> String {
    let input = format!("{order_id}{status_code}{gross_amount}{server_key}");

    hex::encode(Sha512::digest(input.as_bytes()))
}

/// SPNPay callback signature: `hmac_sha512(secret + json_encode(payload), token)`.
///
/// The payload is the full request body, encoded exactly as PHP's
/// `json_encode` writes it; callers pass the raw body when they have it.
pub fn spnpay_callback(secret: &str, payload_json: &str, token: &str) -> String {
    let message = format!("{secret}{payload_json}");

    hmac_hex::<HmacSha512>(token.as_bytes(), message.as_bytes())
}

/// Bank AGI symmetric signature over `METHOD:path:token:sha256(body):timestamp`.
///
/// `secret` is Base64, and the whitespace of the body is removed before it is
/// hashed, as the PHP app does with `preg_replace('/\s+/', '', $body)`.
pub fn bank_agi_symmetric(
    secret_base64: &str,
    method: &str,
    path: &str,
    token: &str,
    body: &str,
    timestamp: &str,
) -> Result<String, SignatureError> {
    let secret = base64::engine::general_purpose::STANDARD
        .decode(secret_base64)
        .map_err(|_| SignatureError::InvalidBase64Secret)?;
    if secret.is_empty() {
        return Err(SignatureError::InvalidBase64Secret);
    }

    let compact: String = body.chars().filter(|character| !character.is_whitespace()).collect();
    let body_hash = hex::encode(Sha256::digest(compact.as_bytes()));
    let string_to_sign = format!("{}:{path}:{token}:{body_hash}:{timestamp}", method.to_uppercase());

    Ok(hmac_hex::<HmacSha512>(&secret, string_to_sign.as_bytes()))
}

/// Bank AGI asymmetric signature: RSA-SHA256 over `clientId|timestamp`, Base64.
pub fn bank_agi_asymmetric(
    client_id: &str,
    timestamp: &str,
    private_key_pem: &str,
) -> Result<String, SignatureError> {
    let pem = private_key_pem.replace("\\n", "\n");
    let key = openssl::pkey::PKey::private_key_from_pem(pem.as_bytes())
        .map_err(|error| SignatureError::InvalidPrivateKey(error.to_string()))?;

    let mut signer = openssl::sign::Signer::new(openssl::hash::MessageDigest::sha256(), &key)
        .map_err(|error| SignatureError::SigningFailed(error.to_string()))?;
    signer
        .update(format!("{client_id}|{timestamp}").as_bytes())
        .map_err(|error| SignatureError::SigningFailed(error.to_string()))?;

    let signature = signer
        .sign_to_vec()
        .map_err(|error| SignatureError::SigningFailed(error.to_string()))?;

    Ok(base64::engine::general_purpose::STANDARD.encode(signature))
}

/// Verify an RSA-SHA256 signature against a PEM public key.
pub fn verify_rsa_sha256(
    message: &str,
    signature_base64: &str,
    public_key_pem: &str,
) -> Result<bool, SignatureError> {
    let pem = public_key_pem.replace("\\n", "\n");
    let key = openssl::pkey::PKey::public_key_from_pem(pem.as_bytes())
        .map_err(|error| SignatureError::InvalidPrivateKey(error.to_string()))?;

    let signature = base64::engine::general_purpose::STANDARD
        .decode(signature_base64)
        .map_err(|_| SignatureError::InvalidBase64Secret)?;

    let mut verifier = openssl::sign::Verifier::new(openssl::hash::MessageDigest::sha256(), &key)
        .map_err(|error| SignatureError::SigningFailed(error.to_string()))?;
    verifier
        .update(message.as_bytes())
        .map_err(|error| SignatureError::SigningFailed(error.to_string()))?;

    verifier
        .verify(&signature)
        .map_err(|error| SignatureError::SigningFailed(error.to_string()))
}

/// Paprika SNAP signature: RSA-SHA256 over the SNAP string-to-sign.
pub fn paprika_asymmetric(string_to_sign: &str, private_key_pem: &str) -> Result<String, SignatureError> {
    bank_agi_asymmetric_raw(string_to_sign, private_key_pem)
}

fn bank_agi_asymmetric_raw(message: &str, private_key_pem: &str) -> Result<String, SignatureError> {
    let pem = private_key_pem.replace("\\n", "\n");
    let key = openssl::pkey::PKey::private_key_from_pem(pem.as_bytes())
        .map_err(|error| SignatureError::InvalidPrivateKey(error.to_string()))?;

    let mut signer = openssl::sign::Signer::new(openssl::hash::MessageDigest::sha256(), &key)
        .map_err(|error| SignatureError::SigningFailed(error.to_string()))?;
    signer
        .update(message.as_bytes())
        .map_err(|error| SignatureError::SigningFailed(error.to_string()))?;

    Ok(base64::engine::general_purpose::STANDARD.encode(
        signer
            .sign_to_vec()
            .map_err(|error| SignatureError::SigningFailed(error.to_string()))?,
    ))
}

/// Stripe webhook signature: `v1 = hmac_sha256("{t}.{payload}", secret)`.
///
/// Returns the decoded event, or `None` when the signature is wrong or the
/// timestamp is outside the tolerance.
pub fn stripe_verify(
    payload: &str,
    signature_header: &str,
    secret: &str,
    tolerance_seconds: i64,
    now: i64,
) -> Option<serde_json::Value> {
    if secret.is_empty() || signature_header.is_empty() {
        return None;
    }

    let mut timestamp: Option<i64> = None;
    let mut signatures: Vec<&str> = Vec::new();

    for part in signature_header.split(',') {
        let mut pair = part.trim().splitn(2, '=');
        let (Some(name), Some(value)) = (pair.next(), pair.next()) else {
            continue;
        };

        match name {
            "t" => timestamp = value.parse().ok(),
            "v1" => signatures.push(value),
            _ => {}
        }
    }

    let timestamp = timestamp?;
    if signatures.is_empty() {
        return None;
    }
    if tolerance_seconds > 0 && (now - timestamp).abs() > tolerance_seconds {
        return None;
    }

    let expected = hmac_hex::<HmacSha256>(secret.as_bytes(), format!("{timestamp}.{payload}").as_bytes());

    let valid = signatures.iter().any(|candidate| {
        constant_time_eq(expected.as_bytes(), candidate.as_bytes())
    });
    if !valid {
        return None;
    }

    serde_json::from_str(payload).ok()
}

/// HMAC-SHA512 in Base64, as SNAP (Paprika, Bank AGI token) expects.
pub fn hmac_sha512_base64(key: &[u8], message: &[u8]) -> Option<String> {
    let mut mac = <HmacSha512 as hmac::digest::KeyInit>::new_from_slice(key).ok()?;
    mac.update(message);

    Some(base64::engine::general_purpose::STANDARD.encode(mac.finalize().into_bytes()))
}

/// Hex HMAC with the given digest.
fn hmac_hex<M>(key: &[u8], message: &[u8]) -> String
where
    M: Mac + hmac::digest::KeyInit,
{
    let mut mac = <M as hmac::digest::KeyInit>::new_from_slice(key).expect("HMAC accepts any key length");
    mac.update(message);

    hex::encode(mac.finalize().into_bytes())
}

/// Compare two byte strings without leaking where they differ.
fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    use subtle::ConstantTimeEq as _;

    left.ct_eq(right).into()
}
