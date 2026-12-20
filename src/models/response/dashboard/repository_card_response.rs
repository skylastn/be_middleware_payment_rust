//! `RepositoryCard`: dashboard payload.

use serde::Serialize;

/// One repository card.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct RepositoryCard {
    pub id: String,
    pub gateway: String,
    pub mode: String,
}
