//! `ProjectCard`: dashboard payload.

use serde::Serialize;

/// One project card.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ProjectCard {
    pub name: String,
    pub r#type: String,
    pub slug: String,
    pub callback: String,
}
