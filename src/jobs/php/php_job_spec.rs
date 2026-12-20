//! One job's PHP class and fields.

use crate::jobs::php::PhpField;

/// One job's PHP class and fields.
pub struct PhpJobSpec {
    pub php_class: &'static str,
    pub rust_name: &'static str,
    pub fields: Vec<PhpField>,
}
