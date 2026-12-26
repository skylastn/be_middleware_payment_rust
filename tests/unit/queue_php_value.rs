use app::queue::php_value::PhpValue;

#[test]
fn a_job_command_round_trips() {
    let source = r#"O:29:"App\Jobs\SendMerchantCallback":3:{s:5:"token";s:3:"tok";s:6:"params";a:2:{s:1:"a";i:1;s:11:"paymentCode";N;}s:11:"urlCallback";s:17:"https://x.invalid";}"#;
    let value = PhpValue::parse(source).expect("the PHP value parses");
    assert_eq!(value.serialize(), source);

    let PhpValue::Object { class, properties } = &value else {
        panic!("an object");
    };
    assert_eq!(class, "App\\Jobs\\SendMerchantCallback");
    assert_eq!(properties.len(), 3);

    let json = value.to_json();
    assert_eq!(json["token"], serde_json::json!("tok"));
    assert_eq!(json["urlCallback"], serde_json::json!("https://x.invalid"));
    assert_eq!(json["params"]["a"], serde_json::json!(1));
    assert_eq!(json["params"]["paymentCode"], serde_json::Value::Null);
}

#[test]
fn a_backed_enum_is_read_as_its_case() {
    let source = r#"O:30:"App\Jobs\ProcessAgiCallbackJob":3:{s:7:"rawBody";s:2:"{}";s:7:"orderId";s:14:"20240101-00001";s:6:"status";E:29:"App\Enums\OrderStatus:SUCCESS";}"#;
    let value = PhpValue::parse(source).expect("the PHP value parses");
    assert_eq!(value.serialize(), source);
    assert_eq!(value.to_json()["status"], serde_json::json!("SUCCESS"));
}

#[test]
fn integers_and_floats_keep_their_types() {
    let value = PhpValue::parse("a:3:{i:0;i:1;i:1;d:1.5;i:2;s:1:\"x\";}").expect("parses");
    assert_eq!(value.to_json(), serde_json::json!([1, 1.5, "x"]));
    assert_eq!(value.serialize(), "a:3:{i:0;i:1;i:1;d:1.5;i:2;s:1:\"x\";}");
}
