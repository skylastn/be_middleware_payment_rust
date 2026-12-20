//! One field of a job, in both apps' names.

use crate::jobs::php::PhpKind;

/// One field of a job, in both apps' names.
pub struct PhpField {
    pub rust: &'static str,
    pub php: &'static str,
    pub kind: PhpKind,
}
