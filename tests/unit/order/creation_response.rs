use app::enums::ProjectSlug;
use app::models::response::gateway::OrderCreationResult;
use serde_json::json;

#[test]
fn bank_agi_payload_is_not_double_wrapped() {
    let result = OrderCreationResult {
        message: String::from("Success Create Order AGI QRIS"),
        link: Some(String::from("00020101")),
        data: json!({
            "reference": "FOOD-1",
            "link": "00020101",
            "qr_string": "00020101",
            "result": {"qrContent": "00020101", "referenceNo": "REF-1"},
            "message": "Success Create Order AGI QRIS",
        }),
    };

    let payload = result.to_api_payload(ProjectSlug::BankAgi);
    assert_eq!(payload["qr_string"], json!("00020101"));
    assert_eq!(payload["result"]["qrContent"], json!("00020101"));
    assert_eq!(payload["link"], json!("00020101"));
    assert!(payload.get("data").is_none());
}

#[test]
fn paprika_midtrans_duitku_and_spnpay_expose_result_like_php() {
    let paprika = OrderCreationResult {
        message: String::from("Success Create Order Paprika"),
        link: Some(String::from("00020102")),
        data: json!({"qrContent": "00020102", "responseCode": "2004700"}),
    };
    let payload = paprika.to_api_payload(ProjectSlug::Paprika);
    assert_eq!(payload["result"]["qrContent"], json!("00020102"));
    assert_eq!(payload["link"], json!("00020102"));
    assert!(payload.get("data").is_none());

    let duitku_payment = OrderCreationResult {
        message: String::from("Success Create Order Payment Duitku"),
        link: Some(String::from("https://pay.duitku.test")),
        data: json!({"result": {"qrString": "QR-DUITKU"}, "value": "QR-DUITKU"}),
    };
    let payload = duitku_payment.to_api_payload(ProjectSlug::Duitku);
    assert_eq!(payload["result"]["qrString"], json!("QR-DUITKU"));
    assert_eq!(payload["value"], json!("QR-DUITKU"));
    assert_eq!(payload["link"], json!("https://pay.duitku.test"));
    assert!(payload.get("data").is_none());

    let spnpay = OrderCreationResult {
        message: String::from("Success Create Order Payment SPNPay"),
        link: None,
        data: json!({"qris": {"content": "QR-SPN"}}),
    };
    let payload = spnpay.to_api_payload(ProjectSlug::Spnpay);
    assert_eq!(payload["result"]["qris"]["content"], json!("QR-SPN"));
    assert!(payload.get("link").is_none());
}

#[test]
fn stripe_flattens_metadata_and_xendit_keeps_data_key() {
    let stripe = OrderCreationResult {
        message: String::from("Success Create Order"),
        link: Some(String::from("https://checkout.stripe.test")),
        data: json!({
            "reference": "ST-1",
            "merchantOrderId": "1",
            "status": "open",
            "link": "https://checkout.stripe.test",
            "data": {"id": "cs_1"},
        }),
    };
    let payload = stripe.to_api_payload(ProjectSlug::Stripe);
    assert_eq!(payload["reference"], json!("ST-1"));
    assert_eq!(payload["data"]["id"], json!("cs_1"));
    assert_eq!(payload["message"], json!("Success Create Order"));

    let xendit = OrderCreationResult {
        message: String::from("Success Create Order"),
        link: Some(String::from("https://checkout.xendit.test")),
        data: json!({"id": "inv_1"}),
    };
    let payload = xendit.to_api_payload(ProjectSlug::Xendit);
    assert_eq!(payload["data"]["id"], json!("inv_1"));
    assert_eq!(payload["link"], json!("https://checkout.xendit.test"));
    assert_eq!(payload["message"], json!("Success Create Order"));
}
