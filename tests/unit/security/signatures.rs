//! Signature parity with the PHP services and their test vectors.

use app::support::signature::{
    bank_agi_symmetric, duitku_callback, midtrans_notification, spnpay_callback, stripe_verify,
};

#[test]
fn bank_agi_symmetric_matches_the_php_vector() {
    // Vector from tests/Unit/BankAgiSignatureTest.php.
    let signature = bank_agi_symmetric(
        "YWdpLXRlc3Qtc2VjcmV0",
        "POST",
        "/snap/api/v1.0/qr/qr-mpm-generate",
        "token-123",
        "{\n  \"hello\": \"Bank Artha Graha\"\n}",
        "2025-07-28T09:57:26+07:00",
    )
    .expect("the vector signs");

    assert_eq!(
        signature,
        "09a475b243317f28893b337e8a5e3ec557144334e4bfcda3c8d4e515c6573b6e7654e0d879f7f256fc6a9f1c45d03d39e8f849ee448a9a8d5fd74bf8f523da81"
    );
}

#[test]
fn bank_agi_symmetric_removes_all_whitespace_before_hashing() {
    // The second PHP test: whitespace is stripped, so a pretty body and its
    // compact form sign identically, and the method is upper-cased.
    let body = r#"{"name":"Artha  Graha","quote":"a\" b","url":"https:\/\/ag.co.id","unicode":"\u0041"}"#;
    let pretty = r#"{
  "name": "Artha  Graha",
  "quote": "a\" b",
  "url": "https:\/\/ag.co.id",
  "unicode": "\u0041"
}"#;

    let compact_signature = bank_agi_symmetric(
        &base64_encode(b"secret"),
        "POST",
        "/notify",
        "token",
        body,
        "timestamp",
    )
    .unwrap();
    let pretty_signature =
        bank_agi_symmetric(&base64_encode(b"secret"), "post", "/notify", "token", pretty, "timestamp")
            .unwrap();

    assert_eq!(compact_signature, pretty_signature);
}

#[test]
fn bank_agi_symmetric_rejects_an_invalid_base64_secret() {
    assert!(bank_agi_symmetric("not!base64", "POST", "/notify", "token", "{}", "timestamp").is_err());
}

#[test]
fn duitku_signature_is_lowercase_md5() {
    // md5("merchant" + "10000" + "ORDER-1" + "key")
    let signature = duitku_callback("merchant", "10000", "ORDER-1", "key");

    let expected = {
        use md5::Digest as _;
        hex::encode(md5::Md5::digest(b"merchant10000ORDER-1key"))
    };
    assert_eq!(signature, expected);
    assert_eq!(signature.len(), 32);
    assert!(signature.chars().all(|character| character.is_ascii_hexdigit() && !character.is_uppercase()));
}

#[test]
fn midtrans_signature_is_sha512_hex() {
    let signature = midtrans_notification("order-1", "200", "10000.00", "SB-Mid-server-key");

    let expected = {
        use sha2::Digest as _;
        hex::encode(sha2::Sha512::digest(b"order-120010000.00SB-Mid-server-key"))
    };

    assert_eq!(signature, expected);
    assert_eq!(signature.len(), 128);
}

#[test]
fn spnpay_signature_is_hmac_sha512_of_secret_and_payload() {
    // signature = hash_hmac('sha512', secret . json_encode(payload), token)
    let payload = r#"{"responseData":{"merchantRef":"SPN-INV-1","status":"success"}}"#;
    let signature = spnpay_callback("sk", payload, "tk");

    let expected = {
        use hmac::Mac as _;
        let mut mac = hmac::Hmac::<sha2::Sha512>::new_from_slice(b"tk").unwrap();
        mac.update(format!("sk{payload}").as_bytes());
        hex::encode(mac.finalize().into_bytes())
    };

    assert_eq!(signature, expected);
}

#[test]
fn stripe_signature_accepts_a_valid_header() {
    let payload = r#"{"id":"evt_1","type":"payment_intent.succeeded"}"#;
    let secret = "whsec_test";
    let timestamp = 1_700_000_000_i64;

    let signed = {
        use hmac::Mac as _;
        let mut mac = hmac::Hmac::<sha2::Sha256>::new_from_slice(secret.as_bytes()).unwrap();
        mac.update(format!("{timestamp}.{payload}").as_bytes());
        hex::encode(mac.finalize().into_bytes())
    };
    let header = format!("t={timestamp},v1={signed}");

    let event = stripe_verify(payload, &header, secret, 300, timestamp + 10);
    assert!(event.is_some(), "a fresh, correctly signed event is accepted");

    // The same header outside the tolerance window is rejected.
    assert!(stripe_verify(payload, &header, secret, 300, timestamp + 301).is_none());
    // A tampered payload is rejected.
    assert!(stripe_verify("{}", &header, secret, 300, timestamp).is_none());
    // A missing secret or header is rejected.
    assert!(stripe_verify(payload, &header, "", 300, timestamp).is_none());
    assert!(stripe_verify(payload, "", secret, 300, timestamp).is_none());
}

fn base64_encode(value: &[u8]) -> String {
    use base64::Engine as _;

    base64::engine::general_purpose::STANDARD.encode(value)
}
