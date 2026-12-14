//! Adapters: turn a source into units (`{loc, text}`), whatever its format.
//! A locator is a page number for paged sources, else a section anchor.

use crate::assess::{Flag, assess};
use crate::clean::clean;
use crate::manifest::{Book, Format, Manifest, ext};
use anyhow::{Context, bail};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Where a unit's text comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Method {
    /// The adapter (pdftotext, the text file, the command).
    Extracted,
    /// Transcribed by the LLM repair stage.
    Llm,
    /// Written or corrected by hand.
    User,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Unit {
    pub loc: String,
    pub text: String,
    pub method: Method,
    /// The quality gate's verdict on the *extracted* text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flag: Option<Flag>,
}

/// Bumped whenever extraction or cleaning changes, to invalidate caches.
const EXTRACT_VERSION: u32 = 1;

/// A key that changes whenever the source or the cleaning rules change.
pub fn source_key(m: &Manifest, b: &Book) -> anyhow::Result<String> {
    let src = m.source(b);
    let mut parts = vec![
        format!("v{EXTRACT_VERSION}"),
        format!("{:?}", b.format(m.root())),
        m.strip_hash(),
        b.command.join("\u{1f}"),
    ];
    for f in source_files(&src)? {
        let meta = std::fs::metadata(&f).with_context(|| format!("{}", f.display()))?;
        let mtime = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        // Relative to the manifest: the same library reached by another path
        // keeps its key.
        let rel = f.strip_prefix(m.root()).unwrap_or(&f);
        parts.push(format!("{}:{}:{}", rel.display(), meta.len(), mtime));
    }
    Ok(tametable_core::markdown::content_hash(&parts.join("\n")))
}

/// The files a source is made of: itself, or the images of a folder.
fn source_files(src: &Path) -> anyhow::Result<Vec<PathBuf>> {
    if !src.exists() {
        bail!("{} does not exist", src.display());
    }
    if src.is_dir() {
        let mut v: Vec<PathBuf> = std::fs::read_dir(src)?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| is_image(p))
            .collect();
        v.sort();
        Ok(v)
    } else {
        Ok(vec![src.to_path_buf()])
    }
}

fn is_image(p: &Path) -> bool {
    matches!(
        ext(p).as_str(),
        "png" | "jpg" | "jpeg" | "webp" | "tif" | "tiff"
    )
}

/// Extract and clean the units of a book, each with its quality flag.
pub fn extract(m: &Manifest, b: &Book) -> anyhow::Result<Vec<Unit>> {
    let strip = m.strip_regexes()?;
    let src = m.source(b);
    let raw: Vec<(String, String)> = match b.format(m.root()) {
        Format::Pdf => pages(&pdftotext(&src)?),
        Format::Images => source_files(&src)?
            .iter()
            .enumerate()
            .map(|(i, _)| ((i + 1).to_string(), String::new()))
            .collect(),
        Format::Text => {
            let text = std::fs::read_to_string(&src)
                .with_context(|| format!("reading {}", src.display()))?;
            if text.contains('\u{c}') {
                pages(&text)
            } else {
                sections(&text)
            }
        }
        Format::Command => run_command(b, &src)?,
    };
    Ok(raw
        .into_iter()
        .map(|(loc, text)| finish(loc, &text, &strip))
        .collect())
}

fn finish(loc: String, text: &str, strip: &[Regex]) -> Unit {
    let text = clean(text, strip);
    Unit {
        flag: assess(&text),
        loc,
        text,
        method: Method::Extracted,
    }
}

fn pdftotext(src: &Path) -> anyhow::Result<String> {
    let out = Command::new("pdftotext")
        .args(["-enc", "UTF-8"])
        .arg(src)
        .arg("-")
        .output()
        .context("running pdftotext (install poppler-utils)")?;
    if !out.status.success() {
        bail!(
            "pdftotext failed on {}: {}",
            src.display(),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Split on form feeds: one unit per page, numbered from 1. pdftotext ends
/// every page (the last one included) with a form feed.
pub fn pages(text: &str) -> Vec<(String, String)> {
    let mut v: Vec<&str> = text.split('\u{c}').collect();
    if v.len() > 1 && v.last().is_some_and(|s| s.trim().is_empty()) {
        v.pop();
    }
    v.into_iter()
        .enumerate()
        .map(|(i, t)| ((i + 1).to_string(), t.to_string()))
        .collect()
}

/// Split Markdown on headings; a heading's slug is its locator. Text before
/// the first heading is `intro`; without headings, the whole text is `1`.
pub fn sections(text: &str) -> Vec<(String, String)> {
    let heads = tametable_core::markdown::headings(text);
    if heads.is_empty() {
        return vec![("1".into(), text.to_string())];
    }
    let mut out = Vec::new();
    let mut used = std::collections::HashSet::new();
    let first = line_start(text, heads[0].line);
    if !text[..first].trim().is_empty() {
        used.insert("intro".to_string());
        out.push(("intro".into(), text[..first].to_string()));
    }
    for (i, h) in heads.iter().enumerate() {
        let start = line_start(text, h.line);
        let end = heads
            .get(i + 1)
            .map(|n| line_start(text, n.line))
            .unwrap_or(text.len());
        let base = tametable_core::markdown::slugify(&h.text);
        let mut loc = base.clone();
        let mut n = 2;
        while !used.insert(loc.clone()) {
            loc = format!("{base}-{n}");
            n += 1;
        }
        out.push((loc, text[start..end].to_string()));
    }
    out
}

/// Byte offset of 0-based line `line`.
fn line_start(text: &str, line: usize) -> usize {
    if line == 0 {
        return 0;
    }
    text.match_indices('\n')
        .nth(line - 1)
        .map(|(i, _)| i + 1)
        .unwrap_or(text.len())
}

fn run_command(b: &Book, src: &Path) -> anyhow::Result<Vec<(String, String)>> {
    let argv: Vec<String> = b
        .command
        .iter()
        .map(|a| a.replace("{path}", &src.to_string_lossy()))
        .collect();
    let (prog, args) = argv.split_first().context("empty command")?;
    let out = Command::new(prog)
        .args(args)
        .output()
        .with_context(|| format!("running {prog}"))?;
    if !out.status.success() {
        bail!(
            "{prog} failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    #[derive(Deserialize)]
    struct Line {
        loc: serde_json::Value,
        text: String,
    }
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|l| !l.trim().is_empty())
        .enumerate()
        .map(|(i, l)| {
            let line: Line = serde_json::from_str(l)
                .with_context(|| format!("{prog}: output line {} is not {{loc, text}}", i + 1))?;
            let loc = match line.loc {
                serde_json::Value::String(s) => s,
                v => v.to_string(),
            };
            Ok((loc, line.text))
        })
        .collect()
}

/// An image of the unit, for the LLM to read: a PNG rendered from the PDF
/// page, or the scan itself. None for text sources.
pub fn render(
    m: &Manifest,
    b: &Book,
    loc: &str,
    out_dir: &Path,
) -> anyhow::Result<Option<PathBuf>> {
    let src = m.source(b);
    match b.format(m.root()) {
        Format::Pdf => {
            let page: u32 = loc.parse().context("PDF locators are page numbers")?;
            std::fs::create_dir_all(out_dir)?;
            let prefix = out_dir.join(format!("{}-p{page:04}", b.id));
            let status = Command::new("pdftoppm")
                .args(["-r", "150", "-png", "-singlefile"])
                .args(["-f", &page.to_string(), "-l", &page.to_string()])
                .arg(&src)
                .arg(&prefix)
                .status()
                .context("running pdftoppm (install poppler-utils)")?;
            if !status.success() {
                bail!("pdftoppm failed on {} page {page}", src.display());
            }
            Ok(Some(prefix.with_extension("png")))
        }
        Format::Images => {
            let i: usize = loc.parse().context("image locators are numbers")?;
            Ok(source_files(&src)?.get(i.wrapping_sub(1)).cloned())
        }
        Format::Text | Format::Command => Ok(None),
    }
}

/// `p. 42` for pages, `§ slug` otherwise; `page_offset` applied.
pub fn loc_label(b: &Book, loc: &str) -> String {
    match loc.parse::<i64>() {
        Ok(n) => format!("p. {}", b.printed_page(n)),
        Err(_) => format!("§ {loc}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_pages() {
        let p = pages("one\u{c}two\u{c}");
        assert_eq!(p.len(), 2);
        assert_eq!(p[1], ("2".into(), "two".into()));
        // A blank page in the middle keeps its number.
        let p = pages("a\u{c}\u{c}c\u{c}");
        assert_eq!(
            p.iter().map(|x| x.0.as_str()).collect::<Vec<_>>(),
            ["1", "2", "3"]
        );
    }

    #[test]
    fn splits_sections() {
        let s = sections("pre\n# Le Feu\nbrûle\n## Le Feu\nencore\n");
        let locs: Vec<_> = s.iter().map(|x| x.0.as_str()).collect();
        assert_eq!(locs, ["intro", "le-feu", "le-feu-2"]);
        assert!(s[1].1.starts_with("# Le Feu\nbrûle"));
        assert_eq!(sections("no heading")[0].0, "1");
    }

    #[test]
    fn command_adapter() {
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("x.sh");
        std::fs::write(
            &script,
            "#!/bin/sh\necho '{\"loc\": 1, \"text\": \"hello from '\"$1\"'\"}'\necho '{\"loc\": \"b\", \"text\": \"two\"}'\n",
        )
        .unwrap();
        std::fs::write(dir.path().join("src.bin"), b"").unwrap();
        let toml = format!(
            "[[book]]\nid = \"c\"\ntitle = \"C\"\npath = \"src.bin\"\nformat = \"command\"\ncommand = [\"sh\", \"{}\", \"{{path}}\"]\n",
            script.display()
        );
        std::fs::write(dir.path().join("library.toml"), toml).unwrap();
        let m = Manifest::load(&dir.path().join("library.toml")).unwrap();
        let u = extract(&m, &m.books[0]).unwrap();
        assert_eq!(u.len(), 2);
        assert_eq!(u[0].loc, "1");
        assert!(u[0].text.starts_with("hello from /"));
        assert_eq!(u[0].flag, Some(Flag::Empty));
        assert_eq!(u[1].loc, "b");
    }
}
