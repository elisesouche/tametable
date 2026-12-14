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
//! [llm]          # `tametable library enrich`
//! command = "claude"
//! repair_model = "sonnet"
//! enrich_model = "haiku"
//! jobs = 4
//! ```

use serde::Deserialize;
use std::path::PathBuf;

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub chat: Chat,
    pub llm: Llm,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Chat {
    pub terminal: Option<Vec<String>>,
    pub command: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Llm {
    pub command: String,
    pub repair_model: String,
    pub enrich_model: String,
    pub jobs: usize,
}

impl Default for Llm {
    fn default() -> Self {
        Llm {
            command: "claude".into(),
            repair_model: "sonnet".into(),
            enrich_model: "haiku".into(),
            jobs: 4,
        }
    }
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
        let s: Settings =
            toml::from_str("[chat]\nterminal = [\"foot\"]\n[llm]\njobs = 2\n").unwrap();
        assert_eq!(s.chat.terminal.unwrap(), ["foot"]);
        assert_eq!(s.llm.jobs, 2);
        assert_eq!(s.llm.repair_model, "sonnet");
        let s: Settings = toml::from_str("").unwrap();
        assert!(s.chat.command.is_none());
    }
}
