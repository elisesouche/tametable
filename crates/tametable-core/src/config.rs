//! Vault configuration: `.tametable/config.toml`.
//!
//! The layout is imposed: every record kind lives in its own top-level folder.
//! Kinds are declared here so other games can add or rename them.

use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

pub const CONFIG_DIR: &str = ".tametable";
pub const CONFIG_FILE: &str = "config.toml";
/// The single top-level record, outside any kind folder.
pub const CAMPAIGN_ID: &str = "campaign";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct KindDef {
    /// Kind name, e.g. `scene`.
    pub name: String,
    /// Folder holding records of this kind, e.g. `scenes`.
    pub dir: String,
    /// Human label, e.g. `Scenes`.
    pub label: String,
    /// Frontmatter keys whose values are record ids (lists or scalars).
    #[serde(default)]
    pub refs: Vec<String>,
    /// Game-specific fields shown in the record header.
    #[serde(default)]
    pub fields: Vec<FieldDef>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FieldDef {
    pub key: String,
    #[serde(default)]
    pub label: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Config {
    #[serde(default = "default_game")]
    pub game: String,
    /// Path of the game's library manifest (`library.toml`), relative to
    /// the vault root; `~/` is expanded. Books are shared by every vault
    /// of a game, so they are declared outside the vault.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub library: Option<String>,
    #[serde(default = "default_kinds", rename = "kind")]
    pub kinds: Vec<KindDef>,
}

fn default_game() -> String {
    "generic".into()
}

fn kind(name: &str, dir: &str, label: &str, refs: &[&str]) -> KindDef {
    KindDef {
        name: name.into(),
        dir: dir.into(),
        label: label.into(),
        refs: refs.iter().map(|s| s.to_string()).collect(),
        fields: vec![],
    }
}

pub fn default_kinds() -> Vec<KindDef> {
    vec![
        kind(
            "scene",
            "scenes",
            "Scenes",
            &["next", "places", "characters", "items"],
        ),
        kind("place", "places", "Places", &["parent"]),
        kind(
            "character",
            "characters",
            "Characters",
            &["factions", "places"],
        ),
        kind("pc", "pcs", "Player characters", &["factions"]),
        kind("faction", "factions", "Factions", &["members"]),
        kind("item", "items", "Items", &["owner"]),
        kind("session", "sessions", "Sessions", &["scenes"]),
        kind("note", "notes", "Notes", &[]),
        kind("handout", "handouts", "Handouts", &["scenes"]),
    ]
}

impl Default for Config {
    fn default() -> Self {
        Config {
            game: default_game(),
            library: None,
            kinds: default_kinds(),
        }
    }
}

impl Config {
    /// `<root>/.tametable/config.toml`.
    pub fn path(root: &Path) -> PathBuf {
        root.join(CONFIG_DIR).join(CONFIG_FILE)
    }

    pub fn load(root: &Path) -> anyhow::Result<Self> {
        let p = Self::path(root);
        if !p.exists() {
            return Ok(Config::default());
        }
        let text = std::fs::read_to_string(&p)?;
        Ok(toml::from_str(&text)?)
    }

    pub fn to_toml(&self) -> String {
        toml::to_string_pretty(self).expect("config serializes")
    }

    pub fn kind(&self, name: &str) -> Option<&KindDef> {
        self.kinds.iter().find(|k| k.name == name)
    }

    /// The library manifest this vault points at, if any.
    pub fn library_path(&self, root: &Path) -> Option<PathBuf> {
        let p = self.library.as_deref()?.trim();
        if p.is_empty() {
            return None;
        }
        let path = match p.strip_prefix("~/") {
            Some(rest) => PathBuf::from(std::env::var_os("HOME")?).join(rest),
            None => root.join(p),
        };
        Some(path)
    }

    /// Every frontmatter key that may hold record ids, across all kinds.
    pub fn all_ref_keys(&self) -> HashSet<String> {
        self.kinds
            .iter()
            .flat_map(|k| k.refs.iter().cloned())
            .collect()
    }
}

/// Whether `root` holds a vault (it has a config file).
pub fn is_vault(root: &Path) -> bool {
    Config::path(root).is_file()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_roundtrips_through_toml() {
        let c = Config::default();
        let back: Config = toml::from_str(&c.to_toml()).unwrap();
        assert_eq!(c, back);
    }

    #[test]
    fn partial_config_keeps_defaults() {
        let c: Config = toml::from_str("game = \"nephilim\"").unwrap();
        assert_eq!(c.game, "nephilim");
        assert!(c.kind("scene").is_some());
    }
}
