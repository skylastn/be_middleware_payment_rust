//! A PHP job read from a queued payload.

use serde_json::Value;

/// A PHP job read from a queued payload.
#[derive(Debug, Clone, PartialEq)]
pub struct PhpJob {
    /// The PHP class of the job object, such as `App\Jobs\SendMerchantCallback`.
    pub class: String,
    /// `data.commandName`, when the payload has it.
    pub command_name: Option<String>,
    /// The job's constructor arguments, as JSON.
    pub data: Value,
    /// The attempts already made.
    pub attempts: u32,
    /// The payload's job id.
    pub id: Option<String>,
}

impl PhpJob {
    /// The short class name, such as `SendMerchantCallback`.
    pub fn short_name(&self) -> &str {
        self.class.rsplit('\\').next().unwrap_or(&self.class)
    }
}
