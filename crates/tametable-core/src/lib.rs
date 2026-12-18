//! Core of Tametable: a vault of Markdown records with YAML frontmatter,
//! laid out by kind, linked with `[[wikilinks]]`.

pub mod config;
pub mod markdown;
pub mod recents;
pub mod search;
pub mod settings;
pub mod vault;

pub use config::Config;
pub use recents::Recents;
pub use settings::Settings;
pub use vault::{Issue, LinkEdge, Record, SceneGraph, Vault, VaultError};
