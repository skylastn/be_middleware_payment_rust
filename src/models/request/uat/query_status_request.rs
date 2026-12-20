//! `QueryStatusRequest` (UAT operator endpoints).

use serde::Deserialize;

#[derive(Debug, Deserialize)]
pub struct QueryStatusRequest {
    pub reference: String,
    #[serde(rename = "invalidBillNumber")]
    pub invalid_bill_number: Option<bool>,
}
