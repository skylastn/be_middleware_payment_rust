//! `ProbeBankRequest` (UAT operator endpoints).

use serde::Deserialize;

#[derive(Debug, Deserialize)]
pub struct ProbeBankRequest {
    #[serde(rename = "repositoryId")]
    pub repository_id: String,
    #[serde(rename = "case")]
    pub case_name: String,
}
