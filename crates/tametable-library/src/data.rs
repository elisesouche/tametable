//! What the LLM stages produce for a book, kept beside the manifest in
//! `library/<book>/` because it costs time and money to make again:
//!
//! - `repaired/p0042.md`: a unit transcribed from its image,
//! - `sections.json`: the table of contents,
//! - `sections/<nn>-<slug>.md`: a section's summary, with its page range
//!   and entities in the frontmatter,
//! - `entities.json`: the glossary of the book,
//! - `state.json`: the hash of each generated file as written.
//!
//! These are plain files the GM may correct by hand. A file whose hash no
//! longer matches `state.json` (or that has none) was written by hand: it
//! is never overwritten, and a repaired unit from it counts as `user`.

use crate::units::Method;
use anyhow::Context;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use tametable_core::markdown::content_hash;
use tametable_core::vault::atomic_write;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TocEntry {
    pub title: String,
    #[serde(default = "one")]
    pub level: u8,
    /// Locator of the section's first unit.
    pub start: String,
}

fn one() -> u8 {
    1
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Section {
    pub title: String,
    #[serde(default = "one")]
    pub level: u8,
    pub start: String,
    pub end: String,
    #[serde(default)]
    pub entities: Vec<String>,
    /// The body of the file.
    #[serde(skip_deserializing, default)]
    pub summary: String,
    /// The file, relative to the book's data folder.
    #[serde(skip_deserializing, default)]
    pub file: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entity {
    pub name: String,
    /// `character`, `place`, `faction`, `concept`, `item`, `event`…
    #[serde(rename = "type", default)]
    pub kind: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub locs: Vec<String>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct State {
    files: BTreeMap<String, String>,
}

/// The generated data of one book.
#[derive(Debug, Clone)]
pub struct BookData {
    pub dir: PathBuf,
}

impl BookData {
    pub fn new(library_dir: &Path, book: &str) -> Self {
        BookData {
            dir: library_dir.join(book),
        }
    }

    pub fn repaired_rel(loc: &str) -> String {
        match loc.parse::<u32>() {
            Ok(n) => format!("repaired/p{n:04}.md"),
            Err(_) => format!("repaired/{loc}.md"),
        }
    }

    /// The repaired text of a unit, and who wrote it.
    pub fn repaired(&self, loc: &str) -> Option<(String, Method)> {
        let rel = Self::repaired_rel(loc);
        let text = std::fs::read_to_string(self.dir.join(&rel)).ok()?;
        let method = if self.generated_intact(&rel, &text) {
            Method::Llm
        } else {
            Method::User
        };
        Some((text.trim().to_string(), method))
    }

    /// Every repaired unit, by locator.
    pub fn all_repaired(&self) -> BTreeMap<String, (String, Method)> {
        let mut out = BTreeMap::new();
        let Ok(rd) = std::fs::read_dir(self.dir.join("repaired")) else {
            return out;
        };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            let Some(stem) = name.strip_suffix(".md") else {
                continue;
            };
            let loc = match stem.strip_prefix('p').and_then(|n| n.parse::<u32>().ok()) {
                Some(n) => n.to_string(),
                None => stem.to_string(),
            };
            if let Some(r) = self.repaired(&loc) {
                out.insert(loc, r);
            }
        }
        out
    }

    pub fn toc(&self) -> Vec<TocEntry> {
        std::fs::read_to_string(self.dir.join("sections.json"))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    pub fn sections(&self) -> Vec<Section> {
        let mut out = Vec::new();
        let Ok(rd) = std::fs::read_dir(self.dir.join("sections")) else {
            return out;
        };
        let mut files: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
        files.sort();
        for f in files {
            if f.extension().is_none_or(|e| e != "md") {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&f) else {
                continue;
            };
            let Some((yaml, _, body)) = tametable_core::markdown::split_frontmatter(&text) else {
                continue;
            };
            let Ok(mut s) = serde_norway::from_str::<Section>(yaml) else {
                continue;
            };
            s.summary = text[body..].trim().to_string();
            s.file = format!(
                "sections/{}",
                f.file_name().unwrap_or_default().to_string_lossy()
            );
            out.push(s);
        }
        out
    }

    pub fn entities(&self) -> Vec<Entity> {
        std::fs::read_to_string(self.dir.join("entities.json"))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    /// Whether `rel` exists (generated or hand-written).
    pub fn exists(&self, rel: &str) -> bool {
        self.dir.join(rel).exists()
    }

    /// Whether the file at `rel` is exactly what a stage wrote.
    fn generated_intact(&self, rel: &str, text: &str) -> bool {
        self.state()
            .files
            .get(rel)
            .is_some_and(|h| *h == content_hash(text))
    }

    /// Whether a stage may (over)write `rel`: it does not exist, or it is
    /// still exactly what a stage wrote.
    pub fn writable(&self, rel: &str) -> bool {
        match std::fs::read_to_string(self.dir.join(rel)) {
            Ok(text) => self.generated_intact(rel, &text),
            Err(_) => true,
        }
    }

    /// Write a generated file and record its hash. Returns false (and
    /// writes nothing) when the file was edited by hand.
    pub fn write_generated(&self, rel: &str, text: &str) -> anyhow::Result<bool> {
        if !self.writable(rel) {
            return Ok(false);
        }
        let path = self.dir.join(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        atomic_write(&path, text).with_context(|| format!("writing {}", path.display()))?;
        let mut st = self.state();
        st.files.insert(rel.to_string(), content_hash(text));
        self.save_state(&st)?;
        Ok(true)
    }

    fn state(&self) -> State {
        std::fs::read_to_string(self.dir.join("state.json"))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    fn save_state(&self, st: &State) -> anyhow::Result<()> {
        std::fs::create_dir_all(&self.dir)?;
        atomic_write(
            &self.dir.join("state.json"),
            &serde_json::to_string_pretty(st)?,
        )?;
        Ok(())
    }

    /// A fingerprint of everything here that the index depends on.
    pub fn fingerprint(&self) -> String {
        let mut parts = Vec::new();
        for (loc, (text, m)) in self.all_repaired() {
            parts.push(format!("r:{loc}:{m:?}:{}", content_hash(&text)));
        }
        for s in self.sections() {
            parts.push(format!(
                "s:{}:{}:{}:{}",
                s.title,
                s.start,
                s.end,
                content_hash(&s.summary)
            ));
        }
        if let Ok(t) = std::fs::read_to_string(self.dir.join("entities.json")) {
            parts.push(format!("e:{}", content_hash(&t)));
        }
        if let Ok(t) = std::fs::read_to_string(self.dir.join("sections.json")) {
            parts.push(format!("t:{}", content_hash(&t)));
        }
        content_hash(&parts.join("\n"))
    }
}

/// Render a section file: YAML frontmatter, then the summary.
pub fn section_file(s: &Section) -> String {
    let fm = serde_json::json!({
        "title": s.title,
        "level": s.level,
        "start": s.start,
        "end": s.end,
        "entities": s.entities,
    });
    // JSON is valid YAML flow, one key per line keeps it hand-editable.
    let mut out = String::from("---\n");
    for (k, v) in fm.as_object().unwrap() {
        out.push_str(&format!("{k}: {v}\n"));
    }
    out.push_str("---\n\n");
    out.push_str(s.summary.trim());
    out.push('\n');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hand_edits_are_kept() {
        let dir = tempfile::tempdir().unwrap();
        let d = BookData::new(dir.path(), "b");
        assert!(d.write_generated("repaired/p0003.md", "llm text").unwrap());
        assert_eq!(d.repaired("3"), Some(("llm text".into(), Method::Llm)));
        // A stage may overwrite its own output.
        assert!(
            d.write_generated("repaired/p0003.md", "llm text 2")
                .unwrap()
        );
        // The GM corrects it: now it is theirs.
        std::fs::write(d.dir.join("repaired/p0003.md"), "fixed by hand").unwrap();
        assert_eq!(
            d.repaired("3"),
            Some(("fixed by hand".into(), Method::User))
        );
        assert!(!d.write_generated("repaired/p0003.md", "llm again").unwrap());
        assert_eq!(
            std::fs::read_to_string(d.dir.join("repaired/p0003.md")).unwrap(),
            "fixed by hand"
        );
        // A hand-written file with no state entry is the GM's too.
        std::fs::write(d.dir.join("repaired/intro.md"), "mine").unwrap();
        let all = d.all_repaired();
        assert_eq!(all["intro"].1, Method::User);
        assert_eq!(all["3"].1, Method::User);
    }

    #[test]
    fn sections_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let d = BookData::new(dir.path(), "b");
        let s = Section {
            title: "Le Feu: « Braises »".into(),
            level: 2,
            start: "12".into(),
            end: "20".into(),
            entities: vec!["Ambroise".into()],
            summary: "Un résumé.".into(),
            file: String::new(),
        };
        d.write_generated("sections/01-le-feu.md", &section_file(&s))
            .unwrap();
        let back = d.sections();
        assert_eq!(back.len(), 1);
        assert_eq!(back[0].title, s.title);
        assert_eq!(back[0].end, "20");
        assert_eq!(back[0].entities, ["Ambroise"]);
        assert_eq!(back[0].summary, "Un résumé.");
        assert_eq!(back[0].file, "sections/01-le-feu.md");
    }
}
