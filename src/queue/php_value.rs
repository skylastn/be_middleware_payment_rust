//! PHP's `serialize()` format, enough to read and write Laravel job commands.
//!
//! Laravel stores a queued job's constructor arguments as a PHP-serialized
//! object (`O:29:"App\Jobs\SendMerchantCallback":3:{...}`). The payloads are
//! shared with the PHP app, so a job dispatched by one process has to be
//! readable by the other.

use crate::queue::php_key::PhpKey;

/// A decoded PHP value.
#[derive(Debug, Clone, PartialEq)]
pub enum PhpValue {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Bytes(Vec<u8>),
    /// A PHP array: ordered key/value pairs. Integer keys may be sequential.
    Array(Vec<(PhpKey, PhpValue)>),
    Object {
        class: String,
        properties: Vec<(String, PhpValue)>,
    },
    /// A backed enum: `E:29:"App\Enums\OrderStatus:SUCCESS";`.
    Enum {
        class: String,
        case: String,
    },
}

impl PhpValue {
    pub fn string(&self) -> Option<&str> {
        match self {
            Self::Bytes(bytes) => std::str::from_utf8(bytes).ok(),
            _ => None,
        }
    }

    pub fn int(&self) -> Option<i64> {
        match self {
            Self::Int(value) => Some(*value),
            Self::Float(value) => Some(*value as i64),
            _ => None,
        }
    }

    /// The value as JSON, the shape a Rust job's `data` has.
    pub fn to_json(&self) -> serde_json::Value {
        match self {
            Self::Null => serde_json::Value::Null,
            Self::Bool(value) => serde_json::Value::Bool(*value),
            Self::Int(value) => serde_json::Value::from(*value),
            Self::Float(value) => serde_json::Number::from_f64(*value)
                .map(serde_json::Value::Number)
                .unwrap_or(serde_json::Value::Null),
            Self::Bytes(bytes) => serde_json::Value::String(String::from_utf8_lossy(bytes).into_owned()),
            Self::Array(items) => {
                let sequential = items
                    .iter()
                    .enumerate()
                    .all(|(index, (key, _))| matches!(key, PhpKey::Int(key) if *key == index as i64));
                if sequential && items.iter().all(|(key, _)| matches!(key, PhpKey::Int(_))) {
                    serde_json::Value::Array(items.iter().map(|(_, value)| value.to_json()).collect())
                } else {
                    let mut map = serde_json::Map::new();
                    for (key, value) in items {
                        let key = match key {
                            PhpKey::Int(key) => key.to_string(),
                            PhpKey::String(key) => key.clone(),
                        };
                        map.insert(key, value.to_json());
                    }
                    serde_json::Value::Object(map)
                }
            }
            Self::Object { properties, .. } => {
                let mut map = serde_json::Map::new();
                for (key, value) in properties {
                    map.insert(key.clone(), value.to_json());
                }
                serde_json::Value::Object(map)
            }
            // The only enum field a job carries is the order status, whose
            // PHP case names equal the Rust `OrderStatus` JSON values.
            Self::Enum { case, .. } => serde_json::Value::String(case.clone()),
        }
    }

    /// Parse a PHP `serialize()` string.
    pub fn parse(input: &str) -> Result<Self, String> {
        let bytes = input.as_bytes();
        let mut parser = Parser { bytes, position: 0 };
        let value = parser.value()?;
        if parser.position != bytes.len() {
            return Err(format!("trailing bytes at position {}", parser.position));
        }
        Ok(value)
    }

    /// Write the value in PHP's `serialize()` format.
    pub fn serialize(&self) -> String {
        let mut out = String::new();
        self.write(&mut out);
        out
    }

    fn write(&self, out: &mut String) {
        match self {
            Self::Null => out.push_str("N;"),
            Self::Bool(false) => out.push_str("b:0;"),
            Self::Bool(true) => out.push_str("b:1;"),
            Self::Int(value) => {
                out.push_str("i:");
                out.push_str(&value.to_string());
                out.push(';');
            }
            Self::Float(value) => {
                out.push_str("d:");
                out.push_str(&format!("{value:?}"));
                out.push(';');
            }
            Self::Bytes(bytes) => {
                out.push_str("s:");
                out.push_str(&bytes.len().to_string());
                out.push_str(":\"");
                // PHP strings are byte strings; the bytes here come from JSON
                // strings, which are UTF-8.
                out.push_str(&String::from_utf8_lossy(bytes));
                out.push_str("\";");
            }
            Self::Array(items) => {
                out.push_str("a:");
                out.push_str(&items.len().to_string());
                out.push_str(":{");
                for (key, value) in items {
                    write_key(key, out);
                    value.write(out);
                }
                out.push('}');
            }
            Self::Object { class, properties } => {
                out.push_str("O:");
                out.push_str(&class.len().to_string());
                out.push_str(":\"");
                out.push_str(class);
                out.push_str("\":");
                out.push_str(&properties.len().to_string());
                out.push_str(":{");
                for (name, value) in properties {
                    write_string(name, out);
                    value.write(out);
                }
                out.push('}');
            }
            Self::Enum { class, case } => {
                let name = format!("{class}:{case}");
                out.push_str("E:");
                out.push_str(&name.len().to_string());
                out.push_str(":\"");
                out.push_str(&name);
                out.push_str("\";");
            }
        }
    }
}

fn write_key(key: &PhpKey, out: &mut String) {
    match key {
        PhpKey::Int(value) => {
            out.push_str("i:");
            out.push_str(&value.to_string());
            out.push(';');
        }
        PhpKey::String(value) => write_string(value, out),
    }
}

fn write_string(value: &str, out: &mut String) {
    out.push_str("s:");
    out.push_str(&value.len().to_string());
    out.push_str(":\"");
    out.push_str(value);
    out.push_str("\";");
}

impl From<&serde_json::Value> for PhpValue {
    fn from(value: &serde_json::Value) -> Self {
        match value {
            serde_json::Value::Null => Self::Null,
            serde_json::Value::Bool(value) => Self::Bool(*value),
            serde_json::Value::Number(number) => match number.as_i64() {
                Some(value) => Self::Int(value),
                None => number.as_f64().map(Self::Float).unwrap_or(Self::Null),
            },
            serde_json::Value::String(value) => Self::Bytes(value.clone().into_bytes()),
            serde_json::Value::Array(items) => Self::Array(
                items
                    .iter()
                    .enumerate()
                    .map(|(index, value)| (PhpKey::Int(index as i64), Self::from(value)))
                    .collect(),
            ),
            serde_json::Value::Object(map) => Self::Array(
                map.iter()
                    .map(|(key, value)| (PhpKey::String(key.clone()), Self::from(value)))
                    .collect(),
            ),
        }
    }
}

struct Parser<'a> {
    bytes: &'a [u8],
    position: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.position).copied()
    }

    fn expect(&mut self, expected: u8) -> Result<(), String> {
        match self.peek() {
            Some(actual) if actual == expected => {
                self.position += 1;
                Ok(())
            }
            Some(actual) => Err(format!(
                "expected `{}` at position {}, found `{}`",
                expected as char, self.position, actual as char
            )),
            None => Err("unexpected end of PHP value".to_owned()),
        }
    }

    fn read_until(&mut self, stop: u8) -> Result<&str, String> {
        let start = self.position;
        while let Some(byte) = self.peek() {
            if byte == stop {
                let text = std::str::from_utf8(&self.bytes[start..self.position])
                    .map_err(|_| "PHP value is not UTF-8".to_owned())?;
                self.position += 1;

                return Ok(text);
            }
            self.position += 1;
        }
        Err("unterminated PHP value".to_owned())
    }

    fn length(&mut self) -> Result<usize, String> {
        self.expect(b':')?;
        let digits = self.read_until(b':')?;
        digits.parse::<usize>().map_err(|error| error.to_string())
    }

    fn quoted(&mut self, length: usize) -> Result<String, String> {
        self.expect(b'"')?;
        if self.position + length > self.bytes.len() {
            return Err("PHP string runs past the input".to_owned());
        }
        let bytes = &self.bytes[self.position..self.position + length];
        self.position += length;
        self.expect(b'"')?;

        String::from_utf8(bytes.to_vec()).map_err(|_| "PHP string is not UTF-8".to_owned())
    }

    fn value(&mut self) -> Result<PhpValue, String> {
        let tag = self.peek().ok_or_else(|| "unexpected end of PHP value".to_owned())?;
        self.position += 1;

        match tag {
            b'N' => {
                self.expect(b';')?;
                Ok(PhpValue::Null)
            }
            b'b' => {
                self.expect(b':')?;
                let value = match self.peek() {
                    Some(b'0') => false,
                    Some(b'1') => true,
                    _ => return Err("invalid PHP boolean".to_owned()),
                };
                self.position += 1;
                self.expect(b';')?;
                Ok(PhpValue::Bool(value))
            }
            b'i' => {
                self.expect(b':')?;
                let text = self.read_until(b';')?;
                text.parse::<i64>()
                    .map(PhpValue::Int)
                    .map_err(|error| error.to_string())
            }
            b'd' => {
                self.expect(b':')?;
                let text = self.read_until(b';')?;
                let value = if text.eq_ignore_ascii_case("INF") {
                    f64::INFINITY
                } else if text.eq_ignore_ascii_case("NAN") {
                    f64::NAN
                } else {
                    text.parse::<f64>().map_err(|error| error.to_string())?
                };
                Ok(PhpValue::Float(value))
            }
            b's' => {
                let length = self.length()?;
                let value = self.quoted(length)?.into_bytes();
                self.expect(b';')?;
                Ok(PhpValue::Bytes(value))
            }
            b'a' => {
                let count = self.length()?;
                self.expect(b'{')?;
                let mut items = Vec::with_capacity(count.min(1024));
                for _ in 0..count {
                    let key = match self.peek() {
                        Some(b'i') => {
                            self.position += 1;
                            self.expect(b':')?;
                            PhpKey::Int(self.read_until(b';')?.parse().map_err(|error: std::num::ParseIntError| error.to_string())?)
                        }
                        Some(b's') => {
                            self.position += 1;
                            let length = self.length()?;
                            let key = self.quoted(length)?;
                            self.expect(b';')?;
                            PhpKey::String(key)
                        }
                        _ => return Err("invalid PHP array key".to_owned()),
                    };
                    let value = self.value()?;
                    items.push((key, value));
                }
                self.expect(b'}')?;
                Ok(PhpValue::Array(items))
            }
            b'O' => {
                let name_length = self.length()?;
                let class = self.quoted(name_length)?;
                self.expect(b':')?;
                let count = self.read_until(b':')?.parse::<usize>().map_err(|error| error.to_string())?;
                self.expect(b'{')?;
                let mut properties = Vec::with_capacity(count.min(1024));
                for _ in 0..count {
                    let name = match self.peek() {
                        Some(b's') => {
                            self.position += 1;
                            let length = self.length()?;
                            let name = self.quoted(length)?;
                            self.expect(b';')?;
                            name
                        }
                        _ => return Err("PHP object property name must be a string".to_owned()),
                    };
                    let value = self.value()?;
                    properties.push((name, value));
                }
                self.expect(b'}')?;
                Ok(PhpValue::Object { class, properties })
            }
            b'E' => {
                let name_length = self.length()?;
                let name = self.quoted(name_length)?;
                self.expect(b';')?;
                let (class, case) = name
                    .rsplit_once(':')
                    .ok_or_else(|| "PHP enum value must be `Class:Case`".to_owned())?;
                Ok(PhpValue::Enum {
                    class: class.to_owned(),
                    case: case.to_owned(),
                })
            }
            other => Err(format!("unsupported PHP value tag `{}`", other as char)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
