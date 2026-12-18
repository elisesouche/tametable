//! The user's settings, shared by every vault:
//! `$XDG_CONFIG_HOME/tametable/settings.toml`. Every key is optional.
//!
//! ```toml
//! [chat]
//! # The terminal that runs the chat: argv, `{cwd}` and `{title}` are
//! # replaced, the claude command line is appended. Default: $TERMINAL, else
//! # the first of kitty, ghostty, foot, alacritty, wezterm, xterm found.
//! terminal = ["kitty", "--directory", "{cwd}", "--title", "{title}", "--"]
//! command = "claude"
//!
//! [library]
//! # The program that reads the pages the PDF text layer got wrong; `{image}` is
//! # the page image, the text goes to stdout. Default: tesseract when found.
//! # An empty list turns OCR off.
//! ocr = ["tesseract", "{image}", "-", "-l", "fra+eng"]
//! # The external PDF viewer (`SPC l o`): `{file}` and `{page}` are replaced.
//! # Default: the first of zathura, evince, okular found, else xdg-open.
//! viewer = ["zathura", "--page={page}", "{file}"]
//! ```

use serde::Deserialize;
use std::path::PathBuf;

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub chat: Chat,
    pub library: LibrarySettings,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Chat {
    pub terminal: Option<Vec<String>>,
    pub command: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct LibrarySettings {
    pub ocr: Option<Vec<String>>,
    pub viewer: Option<Vec<String>>,
}

impl Settings {
    /// `~/.config/tametable/settings.toml`, honoring `XDG_CONFIG_HOME`.
    pub fn default_path() -> Option<PathBuf> {
        crate::recents::config_dir().map(|d| d.join("settings.toml"))
    }

    /// The settings file; missing means defaults, broken is an error (the
    /// user should hear about a typo rather than get a silent default).
    pub fn load() -> anyhow::Result<Self> {
        let Some(file) = Self::default_path() else {
            return Ok(Self::default());
        };
        match std::fs::read_to_string(&file) {
            Ok(t) => toml::from_str(&t).map_err(|e| anyhow::anyhow!("{}: {e}", file.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(anyhow::anyhow!("{}: {e}", file.display())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_settings_keep_defaults() {
        // an old `[llm]` table is ignored, not an error
        let s: Settings = toml::from_str(
            "[chat]\nterminal = [\"foot\"]\n[llm]\njobs = 2\n[library]\nviewer = [\"evince\", \"{file}\"]\n",
        )
        .unwrap();
        assert_eq!(s.chat.terminal.unwrap(), ["foot"]);
        assert_eq!(s.library.viewer.unwrap(), ["evince", "{file}"]);
        assert!(s.library.ocr.is_none());
        let s: Settings = toml::from_str("").unwrap();
        assert!(s.chat.command.is_none());
    }
}
