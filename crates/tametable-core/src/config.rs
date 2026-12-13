//! Vault configuration: `.tametable/config.toml`.
//!
//! The layout is imposed: every record kind lives in its own top-level folder.
//! Kinds are declared here so other games can add or rename them.

use serde::{Deserialize, Serialize};
use std::path::Path;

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
            kinds: default_kinds(),
        }
    }
}

impl Config {
    pub fn load(root: &Path) -> anyhow::Result<Self> {
        let p = root.join(CONFIG_DIR).join(CONFIG_FILE);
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

    pub fn kind_by_dir(&self, dir: &str) -> Option<&KindDef> {
        self.kinds.iter().find(|k| k.dir == dir)
    }

    /// Every frontmatter key that may hold record ids, across kinds.
    pub fn is_ref_key(&self, kind: &str, key: &str) -> bool {
        self.kind(kind)
            .is_some_and(|k| k.refs.iter().any(|r| r == key))
    }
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
