//! Core of Tametable: a vault of Markdown records with YAML frontmatter,
//! laid out by kind, linked with `[[wikilinks]]`.

pub mod config;
pub mod markdown;
pub mod vault;

pub use config::Config;
pub use vault::{Issue, Record, SceneGraph, Vault, VaultError};
