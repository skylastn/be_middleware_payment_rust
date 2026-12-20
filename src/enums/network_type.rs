//! `NetworkType` (`app/Enums/NetworkType.php` and friends).

use serde::{Deserialize, Serialize};

/// HTTP method used by the internal network client.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum NetworkType {
    Get,
    Post,
    Put,
    Patch,
    Delete,
}

impl NetworkType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Post => "POST",
            Self::Put => "PUT",
            Self::Patch => "PATCH",
            Self::Delete => "DELETE",
        }
    }
}
