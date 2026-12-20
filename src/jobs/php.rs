//! The PHP job classes of the Rust jobs, and their field names.
//!
//! A job's class name and constructor field names differ between the two
//! apps: Rust names `url_callback` what PHP calls `urlCallback`, and the
//! registered Rust name is a module path (`app::jobs::...`). The queue driver
//! uses this table to read a PHP payload in Rust, and to write a Rust job as a
//! PHP payload.

use laravel::queue::Job;
use serde_json::Value;

pub mod php_field;
pub mod php_job_spec;
pub mod php_kind;

pub use php_field::PhpField;
pub use php_job_spec::PhpJobSpec;
pub use php_kind::PhpKind;

use crate::jobs::{
    ProcessAgiCallbackJob, SendAdminOtpMail, SendMerchantCallback, SendNotificationJob, SendPayoutCallback,
    TestQueueJob,
};




const fn field(rust: &'static str, php: &'static str) -> PhpField {
    PhpField {
        rust,
        php,
        kind: PhpKind::Plain,
    }
}

const fn enum_field(rust: &'static str, php: &'static str, class: &'static str) -> PhpField {
    PhpField {
        rust,
        php,
        kind: PhpKind::Enum(class),
    }
}

/// Every job both apps define, keyed by PHP class.
pub fn specs() -> Vec<PhpJobSpec> {
    vec![
        PhpJobSpec {
            php_class: "App\\Jobs\\SendMerchantCallback",
            rust_name: SendMerchantCallback::NAME,
            fields: vec![
                field("token", "token"),
                field("params", "params"),
                field("url_callback", "urlCallback"),
            ],
        },
        PhpJobSpec {
            php_class: "App\\Jobs\\SendPayoutCallback",
            rust_name: SendPayoutCallback::NAME,
            fields: vec![
                field("token", "token"),
                field("params", "params"),
                field("url_callback", "urlCallback"),
            ],
        },
        PhpJobSpec {
            php_class: "App\\Jobs\\SendNotificationJob",
            rust_name: SendNotificationJob::NAME,
            fields: vec![field("reference", "reference")],
        },
        PhpJobSpec {
            php_class: "App\\Jobs\\SendAdminOtpMail",
            rust_name: SendAdminOtpMail::NAME,
            fields: vec![
                field("email", "email"),
                field("code", "code"),
                field("ttl_minutes", "ttlMinutes"),
            ],
        },
        PhpJobSpec {
            php_class: "App\\Jobs\\TestQueueJob",
            rust_name: TestQueueJob::NAME,
            fields: vec![field("message", "message")],
        },
        PhpJobSpec {
            php_class: "App\\Jobs\\ProcessAgiCallbackJob",
            rust_name: ProcessAgiCallbackJob::NAME,
            fields: vec![
                field("raw_body", "rawBody"),
                field("order_id", "orderId"),
                enum_field("status", "status", "App\\Enums\\OrderStatus"),
            ],
        },
    ]
}

/// The spec of a PHP job class.
pub fn spec_for_php_class(class: &str) -> Option<PhpJobSpec> {
    specs().into_iter().find(|spec| spec.php_class == class)
}

/// The spec of a Rust job's registered name.
pub fn spec_for_rust_name(name: &str) -> Option<PhpJobSpec> {
    specs().into_iter().find(|spec| spec.rust_name == name)
}

/// The registered Rust name of a PHP job class.
pub fn registered_name_for_php(class: &str) -> Option<&'static str> {
    spec_for_php_class(class).map(|spec| spec.rust_name)
}

/// The PHP class of a Rust job's registered name.
pub fn php_class_for_registered_name(name: &str) -> Option<&'static str> {
    spec_for_rust_name(name).map(|spec| spec.php_class)
}

/// Rename a PHP payload's job arguments to the Rust field names.
pub fn rust_data(class: &str, data: &Value) -> Value {
    let Some(spec) = spec_for_php_class(class) else {
        return data.clone();
    };
    let Some(map) = data.as_object() else {
        return data.clone();
    };

    let mut renamed = serde_json::Map::new();
    for (key, value) in map {
        let field = spec.fields.iter().find(|field| field.php == key.as_str());
        let name = field.map_or(key.as_str(), |field| field.rust);
        let value = match field.map(|field| field.kind) {
            Some(PhpKind::Enum(_)) => match value {
                Value::String(case) => Value::String(case.clone()),
                other => other.clone(),
            },
            _ => value.clone(),
        };
        renamed.insert(name.to_owned(), value);
    }

    // Fields the PHP payload omits keep their Rust default, so a job whose
    // PHP class has an optional constructor argument still restores.
    Value::Object(renamed)
}

/// Build the PHP-serialized command object of a Rust job payload.
pub fn php_command(class: &str, data: &Value) -> String {
    use crate::queue::php_value::PhpValue;

    let spec = spec_for_php_class(class);
    let Some(map) = data.as_object() else {
        return PhpValue::Object {
            class: class.to_owned(),
            properties: Vec::new(),
        }
        .serialize();
    };

    let mut properties = Vec::new();
    for (key, value) in map {
        let field = spec
            .as_ref()
            .and_then(|spec| spec.fields.iter().find(|field| field.rust == key.as_str()));
        let name = field.map_or(key.as_str(), |field| field.php);
        let value = match field.map(|field| field.kind) {
            Some(PhpKind::Enum(enumeration)) => PhpValue::Enum {
                class: enumeration.to_owned(),
                case: value.as_str().unwrap_or_default().to_owned(),
            },
            _ => PhpValue::from(value),
        };
        properties.push((name.to_owned(), value));
    }

    PhpValue::Object {
        class: class.to_owned(),
        properties,
    }
    .serialize()
}

/// The Rust job's retry policy, from its `#[job(...)]` attributes.
pub fn options(name: &str) -> laravel::queue::JobOptions {
    if name == SendMerchantCallback::NAME {
        SendMerchantCallback::options()
    } else if name == SendPayoutCallback::NAME {
        SendPayoutCallback::options()
    } else if name == SendNotificationJob::NAME {
        SendNotificationJob::options()
    } else if name == SendAdminOtpMail::NAME {
        SendAdminOtpMail::options()
    } else if name == TestQueueJob::NAME {
        TestQueueJob::options()
    } else {
        ProcessAgiCallbackJob::options()
    }
}
