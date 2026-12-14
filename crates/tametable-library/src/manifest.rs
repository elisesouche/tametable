//! `library.toml`: the books of a game, declared once and shared by every
//! vault of that game. Paths are relative to the manifest file.

use anyhow::{Context, bail};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// How a source is turned into units.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    /// A PDF; one unit per page (`pdftotext`). Scanned pages come out empty
    /// and are left to the LLM repair stage.
    Pdf,
    /// A folder of page scans (or one image); one unit per image, no text
    /// until repaired.
    Images,
    /// Markdown or plain text: pages if it holds form feeds, else sections
    /// split on headings.
    Text,
    /// Any program printing JSON lines `{"loc": …, "text": …}`.
    Command,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Book {
    /// Short, stable id, used in citations: `[[book:<id>#<loc>]]`.
    pub id: String,
    pub title: String,
    /// The source, relative to the manifest.
    pub path: PathBuf,
    /// `rules`, `lore`, `scenario`, `aid`… free-form, used as a filter.
    #[serde(default = "default_kind")]
    pub kind: String,
    /// Guessed from the path when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<Format>,
    /// Printed page number = PDF page − `page_offset` (display only).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub page_offset: i64,
    /// For `format = "command"`: argv, `{path}` replaced by the source.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub command: Vec<String>,
}

fn default_kind() -> String {
    "rules".into()
}

fn is_zero(n: &i64) -> bool {
    *n == 0
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Manifest {
    #[serde(default)]
    pub name: String,
    /// Regexes; matching lines are dropped from every unit (store
    /// watermarks, running heads).
    #[serde(default)]
    pub strip: Vec<String>,
    #[serde(default, rename = "book")]
    pub books: Vec<Book>,
    /// The manifest file (absolute); not part of the TOML.
    #[serde(skip)]
    pub file: PathBuf,
}

impl Book {
    pub fn format(&self, root: &Path) -> Format {
        if let Some(f) = self.format {
            return f;
        }
        let p = root.join(&self.path);
        if p.is_dir() {
            return Format::Images;
        }
        match ext(&self.path).as_str() {
            "pdf" => Format::Pdf,
            "png" | "jpg" | "jpeg" | "webp" | "tif" | "tiff" => Format::Images,
            _ => Format::Text,
        }
    }

    /// Whether locators are page numbers.
    pub fn paged(&self, root: &Path) -> bool {
        matches!(self.format(root), Format::Pdf | Format::Images)
    }

    /// The page as printed in the book, for display.
    pub fn printed_page(&self, page: i64) -> i64 {
        page - self.page_offset
    }
}

pub fn ext(p: &Path) -> String {
    p.extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

/// Ids are used in links and file names: lowercase ASCII, digits, `-`.
pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

impl Manifest {
    pub fn load(file: &Path) -> anyhow::Result<Self> {
        let text =
            std::fs::read_to_string(file).with_context(|| format!("reading {}", file.display()))?;
        let mut m: Manifest =
            toml::from_str(&text).with_context(|| format!("parsing {}", file.display()))?;
        // Canonical: the cache is keyed by this path, and vaults reach the
        // same manifest through different relative paths.
        m.file = std::fs::canonicalize(file)?;
        m.validate()?;
        Ok(m)
    }

    fn validate(&self) -> anyhow::Result<()> {
        let mut seen = HashSet::new();
        for b in &self.books {
            if !valid_id(&b.id) {
                bail!("book id {:?}: use lowercase letters, digits and -", b.id);
            }
            if !seen.insert(&b.id) {
                bail!("duplicate book id {:?}", b.id);
            }
            if b.format == Some(Format::Command) && b.command.is_empty() {
                bail!("book {:?}: format = \"command\" needs a command", b.id);
            }
        }
        self.strip_regexes()?;
        Ok(())
    }

    /// The folder the manifest sits in; book paths are relative to it.
    pub fn root(&self) -> &Path {
        self.file.parent().unwrap_or(Path::new("."))
    }

    pub fn book(&self, id: &str) -> Option<&Book> {
        self.books.iter().find(|b| b.id == id)
    }

    pub fn source(&self, book: &Book) -> PathBuf {
        self.root().join(&book.path)
    }

    pub fn strip_regexes(&self) -> anyhow::Result<Vec<Regex>> {
        self.strip
            .iter()
            .map(|s| Regex::new(s).with_context(|| format!("strip regex {s:?}")))
            .collect()
    }

    /// Hash of everything that changes how units are cleaned.
    pub fn strip_hash(&self) -> String {
        tametable_core::markdown::content_hash(&self.strip.join("\n"))
    }

    pub fn to_toml(&self) -> String {
        toml::to_string_pretty(self).expect("manifest serializes")
    }
}

/// A starter manifest for every PDF (and other known source) under `dir`,
/// titled after the file name. Meant to be edited by hand.
pub fn starter(dir: &Path) -> anyhow::Result<Manifest> {
    let mut books = Vec::new();
    let mut ids = HashSet::new();
    let mut files: Vec<PathBuf> = Vec::new();
    collect(dir, &mut files)?;
    files.sort();
    for f in files {
        let rel = f.strip_prefix(dir).unwrap_or(&f).to_path_buf();
        let stem = f
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        let mut id = tametable_core::markdown::slugify(&stem);
        if id.is_empty() {
            id = "book".into();
        }
        let base = id.clone();
        let mut n = 2;
        while !ids.insert(id.clone()) {
            id = format!("{base}-{n}");
            n += 1;
        }
        books.push(Book {
            id,
            title: stem.replace('_', " "),
            path: rel,
            kind: default_kind(),
            format: None,
            page_offset: 0,
            command: vec![],
        });
    }
    Ok(Manifest {
        name: dir
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default(),
        strip: vec![],
        books,
        file: dir.join("library.toml"),
    })
}

fn collect(dir: &Path, out: &mut Vec<PathBuf>) -> anyhow::Result<()> {
    for e in std::fs::read_dir(dir)? {
        let p = e?.path();
        let hidden = p
            .file_name()
            .is_some_and(|n| n.to_string_lossy().starts_with('.'));
        if hidden {
            continue;
        }
        if p.is_dir() {
            collect(&p, out)?;
        } else if ext(&p) == "pdf" {
            out.push(p);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_validates() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("library.toml");
        std::fs::write(
            &f,
            r#"
name = "Test"
strip = ['^- \S+@\S+ - \d{8}/']
[[book]]
id = "quintessence"
title = "Quintessence"
path = "b/q.pdf"
page_offset = 2
"#,
        )
        .unwrap();
        let m = Manifest::load(&f).unwrap();
        let b = m.book("quintessence").unwrap();
        assert_eq!(b.kind, "rules");
        assert_eq!(b.format(m.root()), Format::Pdf);
        assert_eq!(b.printed_page(10), 8);
        assert_eq!(m.strip_regexes().unwrap().len(), 1);

        std::fs::write(
            &f,
            "[[book]]\nid = \"Bad Id\"\ntitle = \"x\"\npath = \"x.pdf\"\n",
        )
        .unwrap();
        assert!(Manifest::load(&f).is_err());
        std::fs::write(
            &f,
            "[[book]]\nid = \"a\"\ntitle = \"x\"\npath = \"x.pdf\"\n[[book]]\nid = \"a\"\ntitle = \"y\"\npath = \"y.pdf\"\n",
        )
        .unwrap();
        assert!(Manifest::load(&f).is_err());
    }

    #[test]
    fn starter_lists_pdfs() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("a")).unwrap();
        std::fs::write(dir.path().join("a/Codex_Feu.pdf"), b"").unwrap();
        std::fs::write(dir.path().join("a/notes.txt"), b"").unwrap();
        let m = starter(dir.path()).unwrap();
        assert_eq!(m.books.len(), 1);
        assert_eq!(m.books[0].id, "codex-feu");
        assert_eq!(m.books[0].title, "Codex Feu");
    }
}
