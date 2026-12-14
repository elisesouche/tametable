//! The list of recently opened vaults, kept in the user's config dir
//! (`$XDG_CONFIG_HOME/tametable/vaults.json`). Most recent first.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const MAX: usize = 20;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Recents {
    pub vaults: Vec<PathBuf>,
    #[serde(skip)]
    file: Option<PathBuf>,
}

impl Recents {
    /// `~/.config/tametable/vaults.json`, honoring `XDG_CONFIG_HOME`.
    pub fn default_path() -> Option<PathBuf> {
        config_dir().map(|d| d.join("vaults.json"))
    }

    /// Load from `file`; a missing or unreadable file gives an empty list.
    pub fn load(file: Option<PathBuf>) -> Self {
        let mut r = file
            .as_deref()
            .and_then(|f| std::fs::read_to_string(f).ok())
            .and_then(|t| serde_json::from_str::<Recents>(&t).ok())
            .unwrap_or_default();
        r.file = file;
        r
    }

    pub fn last(&self) -> Option<&Path> {
        self.vaults.first().map(|p| p.as_path())
    }

    /// Move (or add) `vault` to the front and persist. Persisting is best
    /// effort: the list is a convenience, never a reason to fail.
    pub fn touch(&mut self, vault: &Path) {
        self.vaults.retain(|p| p != vault);
        self.vaults.insert(0, vault.to_path_buf());
        self.vaults.truncate(MAX);
        self.save();
    }

    fn save(&self) {
        let Some(f) = &self.file else { return };
        if let Some(dir) = f.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(text) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(f, text);
        }
    }
}

/// `~/.config/tametable`, honoring `XDG_CONFIG_HOME`.
pub fn config_dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(base.join("tametable"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn touch_orders_dedups_and_persists() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("sub/vaults.json");
        let mut r = Recents::load(Some(file.clone()));
        assert!(r.last().is_none());
        r.touch(Path::new("/a"));
        r.touch(Path::new("/b"));
        r.touch(Path::new("/a"));
        let r2 = Recents::load(Some(file));
        assert_eq!(r2.vaults, vec![PathBuf::from("/a"), PathBuf::from("/b")]);
        assert_eq!(r2.last(), Some(Path::new("/a")));
    }
}
