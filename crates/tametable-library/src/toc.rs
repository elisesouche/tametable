//! Tables of contents. Nothing here calls an LLM:
//!
//! - a PDF's own outline (its bookmarks), read at extraction time,
//! - the headings of a text source (each unit is a section),
//! - or `library/<book>/sections.json` beside the manifest: a list of
//!   `{title, level, start}` the GM wrote or corrected by hand, which wins.

use crate::units::Unit;
use anyhow::Context;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::process::Command;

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

/// The hand-written `sections.json` of a book, if any.
pub fn read_override(book_dir: &Path) -> Vec<TocEntry> {
    std::fs::read_to_string(book_dir.join("sections.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

/// The PDF's outline (bookmarks), through poppler's `pdftohtml -xml`.
/// Empty when the PDF has none, or when pdftohtml is missing.
pub fn pdf_outline(pdf: &Path) -> anyhow::Result<Vec<TocEntry>> {
    let out = Command::new("pdftohtml")
        .args(["-xml", "-i", "-q", "-stdout", "-f", "1", "-l", "1"])
        .arg(pdf)
        .output()
        .context("running pdftohtml (install poppler-utils)")?;
    Ok(parse_outline(&String::from_utf8_lossy(&out.stdout)))
}

/// `<outline>` nesting gives the level, `<item page="N">` the start.
pub fn parse_outline(xml: &str) -> Vec<TocEntry> {
    let re =
        regex::Regex::new(r#"(?s)<outline>|</outline>|<item(?:\s+page="(\d+)")?\s*>(.*?)</item>"#)
            .expect("outline regex");
    let tags = regex::Regex::new(r"<[^>]*>").expect("tag regex");
    let mut depth: i32 = 0;
    let mut out = Vec::new();
    for c in re.captures_iter(xml) {
        match &c[0] {
            "<outline>" => depth += 1,
            "</outline>" => depth -= 1,
            _ => {
                let Some(page) = c.get(1) else { continue };
                let raw = tags.replace_all(&c[2], "");
                let title = unescape(&raw)
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ");
                if !title.is_empty() {
                    out.push(TocEntry {
                        title,
                        level: depth.clamp(1, 9) as u8,
                        start: page.as_str().to_string(),
                    });
                }
            }
        }
    }
    out
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// A text source's units are its sections: their headings are the TOC.
pub fn heading_toc(units: &[Unit]) -> Vec<TocEntry> {
    units
        .iter()
        .map(|u| {
            let first = u.text.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
            let hashes = first.chars().take_while(|c| *c == '#').count();
            let title = first.trim_start_matches('#').trim();
            TocEntry {
                title: if hashes > 0 && !title.is_empty() {
                    title.to_string()
                } else {
                    u.loc.clone()
                },
                level: hashes.clamp(1, 9) as u8,
                start: u.loc.clone(),
            }
        })
        .collect()
}

/// Entries whose start exists, in book order, without exact repeats.
pub fn keep_known(toc: Vec<TocEntry>, locs: &[String]) -> Vec<TocEntry> {
    let mut v: Vec<(usize, TocEntry)> = toc
        .into_iter()
        .filter_map(|e| locs.iter().position(|l| *l == e.start).map(|i| (i, e)))
        .collect();
    v.sort_by_key(|(i, _)| *i);
    v.dedup_by(|a, b| a.0 == b.0 && a.1.title == b.1.title);
    v.into_iter().map(|(_, e)| e).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outline_levels_and_pages() {
        let xml = r#"<outline>
<item page="3">Introduction</item>
<outline><item page="5">Le &amp; Feu</item></outline>
<item page="9">Annexes</item>
</outline>"#;
        let t = parse_outline(xml);
        assert_eq!(t.len(), 3);
        assert_eq!(
            (t[1].title.as_str(), t[1].level, t[1].start.as_str()),
            ("Le & Feu", 2, "5")
        );
        assert_eq!(t[2].level, 1);
    }

    #[test]
    fn unknown_starts_are_dropped_and_order_restored() {
        let e = |t: &str, s: &str| TocEntry {
            title: t.into(),
            level: 1,
            start: s.into(),
        };
        let locs: Vec<String> = ["1", "2", "3"].map(String::from).to_vec();
        let k = keep_known(
            vec![e("c", "3"), e("a", "1"), e("x", "99"), e("a", "1")],
            &locs,
        );
        assert_eq!(
            k.iter().map(|e| e.title.as_str()).collect::<Vec<_>>(),
            ["a", "c"]
        );
    }
}
