//! Text-level parsing and editing of a record file: frontmatter, wikilinks,
//! headings. Everything here works on raw text and preserves what it does not
//! touch, so files stay pleasant to edit by hand.

use regex::Regex;
use serde::Serialize;
use std::collections::HashSet;
use std::ops::Range;
use std::sync::LazyLock;

static LINK_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(!?)\[\[([^\[\]|#\n]+)(?:#([^\[\]|\n]*))?(?:\|([^\[\]\n]*))?\]\]").unwrap()
});
static KEY_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^([A-Za-z_][\w-]*)\s*:").unwrap());
/// Where a plain-text mention is not one: Markdown link destinations,
/// `<autolinks>` and HTML tags, bare URLs.
static NOT_TEXT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\]\([^)\n]*\)|<[^>\n]*>|https?://\S+").unwrap());

/// A `[[target#heading|alias]]` link, with byte offsets into the whole file.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Link {
    pub target: String,
    pub heading: Option<String>,
    pub alias: Option<String>,
    pub embed: bool,
    /// Byte range of the whole `[[…]]` (including a leading `!`).
    pub span: Range<usize>,
    /// Byte range of `target` alone.
    pub target_span: Range<usize>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Heading {
    pub level: u8,
    pub text: String,
    /// 0-based line number in the whole file.
    pub line: usize,
}

/// Split a file into frontmatter (YAML, without fences) and body.
/// Returns `(yaml, yaml_range, body_start)`.
pub fn split_frontmatter(text: &str) -> Option<(&str, Range<usize>, usize)> {
    let rest = text.strip_prefix("---")?;
    let first_nl = rest.find('\n')?;
    if !rest[..first_nl].trim().is_empty() {
        return None;
    }
    let yaml_start = 3 + first_nl + 1;
    let mut pos = yaml_start;
    for line in text[yaml_start..].split_inclusive('\n') {
        let l = line.trim_end_matches(['\n', '\r']);
        if l == "---" || l == "..." {
            return Some((&text[yaml_start..pos], yaml_start..pos, pos + line.len()));
        }
        pos += line.len();
    }
    None
}

/// Byte ranges of the file that are code (fenced blocks or inline spans),
/// where links must not be recognized. The ranges are sorted and disjoint.
fn code_ranges(text: &str) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut fence: Option<(char, usize, usize)> = None; // (char, len, start)
    let mut pos = 0;
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim_start();
        let indent = line.len() - trimmed.len();
        let fence_char = trimmed.chars().next().filter(|c| *c == '`' || *c == '~');
        let run = fence_char.map(|c| trimmed.chars().take_while(|x| *x == c).count());
        match (&fence, fence_char, run) {
            (None, Some(c), Some(n)) if n >= 3 && indent < 4 => fence = Some((c, n, pos)),
            (Some((fc, fl, start)), Some(c), Some(n))
                if c == *fc && n >= *fl && trimmed[n..].trim().is_empty() =>
            {
                out.push(*start..pos + line.len());
                fence = None;
            }
            (None, _, _) => {
                // inline code spans
                let bytes = line.as_bytes();
                let mut i = 0;
                while i < bytes.len() {
                    if bytes[i] == b'`' {
                        let n = bytes[i..].iter().take_while(|b| **b == b'`').count();
                        let close = "`".repeat(n);
                        if let Some(j) = line[i + n..].find(&close) {
                            out.push(pos + i..pos + i + n + j + n);
                            i += n + j + n;
                            continue;
                        }
                        i += n;
                        continue;
                    }
                    i += 1;
                }
            }
            _ => {}
        }
        pos += line.len();
    }
    if let Some((_, _, start)) = fence {
        out.push(start..text.len());
    }
    out
}

/// Whether byte `pos` falls in one of `code` (sorted, disjoint, as
/// `code_ranges` returns them).
fn in_code(code: &[Range<usize>], pos: usize) -> bool {
    let i = code.partition_point(|r| r.end <= pos);
    code.get(i).is_some_and(|r| r.contains(&pos))
}

/// Wikilinks and headings of a file, scanning its code only once.
pub fn links_and_headings(text: &str) -> (Vec<Link>, Vec<Heading>) {
    let code = code_ranges(text);
    (links_in(text, &code), headings_in(text, &code))
}

/// All wikilinks in `text` outside code.
pub fn links(text: &str) -> Vec<Link> {
    links_in(text, &code_ranges(text))
}

fn links_in(text: &str, code: &[Range<usize>]) -> Vec<Link> {
    LINK_RE
        .captures_iter(text)
        .filter_map(|c| {
            let whole = c.get(0).unwrap();
            if in_code(code, whole.start()) {
                return None;
            }
            let t = c.get(2).unwrap();
            let raw = t.as_str();
            let lead = raw.len() - raw.trim_start().len();
            let target = raw.trim();
            if target.is_empty() {
                return None;
            }
            let ts = t.start() + lead;
            Some(Link {
                target: target.to_string(),
                heading: c
                    .get(3)
                    .map(|m| m.as_str().trim().to_string())
                    .filter(|s| !s.is_empty()),
                alias: c
                    .get(4)
                    .map(|m| m.as_str().trim().to_string())
                    .filter(|s| !s.is_empty()),
                embed: !c.get(1).unwrap().as_str().is_empty(),
                span: whole.range(),
                target_span: ts..ts + target.len(),
            })
        })
        .collect()
}

/// ATX headings outside fenced code.
pub fn headings(text: &str) -> Vec<Heading> {
    headings_in(text, &code_ranges(text))
}

fn headings_in(text: &str, code: &[Range<usize>]) -> Vec<Heading> {
    let mut out = Vec::new();
    let mut pos = 0;
    for (i, line) in text.split_inclusive('\n').enumerate() {
        if !in_code(code, pos) {
            let hashes = line.chars().take_while(|c| *c == '#').count();
            if (1..=6).contains(&hashes) && line[hashes..].starts_with([' ', '\t']) {
                let t = line[hashes..].trim().trim_end_matches('#').trim();
                out.push(Heading {
                    level: hashes as u8,
                    text: t.to_string(),
                    line: i,
                });
            }
        }
        pos += line.len();
    }
    out
}

/// Case- and accent-insensitive comparison of two characters.
fn same_char(a: char, b: char) -> bool {
    let fold = |c: char| deunicode::deunicode_char(c).unwrap_or("").to_lowercase();
    a == b || a.to_lowercase().eq(b.to_lowercase()) || fold(a) == fold(b)
}

/// Plain-text occurrences of any of `names` in a record file: whole words,
/// case and accents ignored, outside the frontmatter, code, wikilinks and
/// link destinations. Where names overlap, the longest wins. Returns sorted,
/// disjoint byte ranges.
pub fn mentions(text: &str, names: &[&str]) -> Vec<Range<usize>> {
    let mut names: Vec<Vec<char>> = names
        .iter()
        .map(|n| n.trim().chars().collect::<Vec<_>>())
        .filter(|n| !n.is_empty())
        .collect();
    names.sort_by_key(|n| std::cmp::Reverse(n.len()));
    let mut skip = code_ranges(text);
    if let Some((_, _, body)) = split_frontmatter(text) {
        skip.push(0..body);
    }
    skip.extend(LINK_RE.find_iter(text).map(|m| m.range()));
    skip.extend(NOT_TEXT_RE.find_iter(text).map(|m| m.range()));
    let blocked = |r: &Range<usize>| skip.iter().any(|s| s.start < r.end && r.start < s.end);

    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let at = |i: usize| chars.get(i).map_or(text.len(), |c| c.0);
    let word = |i: usize| chars.get(i).is_some_and(|c| c.1.is_alphanumeric());
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let hit = if i == 0 || !word(i - 1) {
            names.iter().find_map(|n| {
                let end = i + n.len();
                let matches = end <= chars.len()
                    && !word(end)
                    && n.iter()
                        .zip(&chars[i..end])
                        .all(|(a, b)| same_char(*a, b.1));
                let r = at(i)..at(end);
                (matches && !blocked(&r)).then_some((end, r))
            })
        } else {
            None
        };
        match hit {
            Some((end, r)) => {
                out.push(r);
                i = end;
            }
            None => i += 1,
        }
    }
    out
}

/// Link targets with this prefix cite a library book, not a record:
/// `[[book:<book id>#<loc>]]` (a page number, or a section anchor).
pub const BOOK_PREFIX: &str = "book:";

/// The book id of a `book:` link target.
pub fn book_target(target: &str) -> Option<&str> {
    target.strip_prefix(BOOK_PREFIX).map(str::trim)
}

/// Turn a frontmatter value into a record id, accepting `id` or `[[id]]`.
pub fn ref_id(s: &str) -> Option<String> {
    let s = s.trim();
    let s = s
        .strip_prefix("[[")
        .and_then(|x| x.strip_suffix("]]"))
        .unwrap_or(s);
    let s = s.split(['|', '#']).next().unwrap_or("").trim();
    (!s.is_empty()).then(|| s.to_string())
}

/// Slug suitable for an id / file name: ASCII, lowercase, dash-separated.
pub fn slugify(title: &str) -> String {
    let ascii = deunicode::deunicode(title).to_lowercase();
    let mut out = String::new();
    for c in ascii.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    let out = out.trim_end_matches('-').to_string();
    if out.is_empty() {
        "untitled".into()
    } else {
        out
    }
}

/// Set (or with `None`, remove) a top-level frontmatter key, in place.
/// The value is written as JSON, which is valid YAML flow syntax.
pub fn set_frontmatter_key(text: &str, key: &str, value: Option<&serde_json::Value>) -> String {
    let rendered = value.map(|v| format!("{key}: {}\n", serde_json::to_string(v).unwrap()));
    let Some((yaml, range, _)) = split_frontmatter(text) else {
        return match rendered {
            Some(r) => format!("---\n{r}---\n{text}"),
            None => text.to_string(),
        };
    };
    let mut out = String::with_capacity(text.len() + 32);
    out.push_str(&text[..range.start]);
    let mut replaced = false;
    let mut skipping = false;
    for line in yaml.split_inclusive('\n') {
        let is_top = KEY_RE.captures(line);
        if skipping {
            let continuation = line.starts_with([' ', '\t', '-']) || line.trim().is_empty();
            if continuation && is_top.is_none() {
                continue;
            }
            skipping = false;
        }
        if let Some(c) = is_top
            && &c[1] == key
        {
            skipping = true;
            if !replaced {
                if let Some(r) = &rendered {
                    out.push_str(r);
                }
                replaced = true;
            }
            continue;
        }
        out.push_str(line);
    }
    if !replaced && let Some(r) = rendered {
        if !out.ends_with('\n') && out.len() > range.start {
            out.push('\n');
        }
        out.push_str(&r);
    }
    out.push_str(&text[range.end..]);
    out
}

/// Rewrite every reference to record `old` (and its sub-notes `old/…`) into
/// `new`: wikilinks anywhere in the file, and bare ids under `ref_keys` in the
/// frontmatter. Returns the new text and the number of rewrites.
pub fn rewrite_refs(
    text: &str,
    old: &str,
    new: &str,
    ref_keys: &HashSet<String>,
) -> (String, usize) {
    let mut edits: Vec<(Range<usize>, String)> = Vec::new();
    for l in links(text) {
        if let Some(rest) = strip_id(&l.target, old) {
            edits.push((l.target_span.clone(), format!("{new}{rest}")));
        }
    }
    if let Some((yaml, range, _)) = split_frontmatter(text) {
        let mut pos = range.start;
        let mut cur_key: Option<String> = None;
        for line in yaml.split_inclusive('\n') {
            if let Some(c) = KEY_RE.captures(line) {
                cur_key = Some(c[1].to_string());
            }
            if cur_key.as_ref().is_some_and(|k| ref_keys.contains(k)) {
                for r in scalar_ranges(line) {
                    let tok = &line[r.clone()];
                    if let Some(rest) = strip_id(tok, old) {
                        let abs = pos + r.start..pos + r.end;
                        if !edits
                            .iter()
                            .any(|(e, _)| e.start <= abs.start && abs.end <= e.end)
                        {
                            edits.push((abs, format!("{new}{rest}")));
                        }
                    }
                }
            }
            pos += line.len();
        }
    }
    edits.sort_by_key(|(r, _)| std::cmp::Reverse(r.start));
    let n = edits.len();
    let mut out = text.to_string();
    for (r, s) in edits {
        out.replace_range(r, &s);
    }
    (out, n)
}

/// If `target` is `old` or `old/sub`, return the suffix after `old`.
fn strip_id<'a>(target: &'a str, old: &str) -> Option<&'a str> {
    let rest = target.strip_prefix(old)?;
    (rest.is_empty() || rest.starts_with('/')).then_some(rest)
}

/// Byte ranges of plain YAML scalar tokens on one frontmatter line, after a
/// `key:`, `- `, `[`, `,` or `to:`; quotes excluded from the range.
fn scalar_ranges(line: &str) -> Vec<Range<usize>> {
    static TOK: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?:^\s*-\s+|:\s+|\[\s*|,\s*)(["']?)([^\s,\[\]{}"'#:|]+)(["']?)"#).unwrap()
    });
    TOK.captures_iter(line)
        .filter_map(|c| {
            let tok = c.get(2)?;
            let after = &line[c.get(0)?.end()..];
            let ok =
                after.is_empty() || after.starts_with([',', ']', '}', '\n', '\r', ' ', '\t', '#']);
            (ok && c[1] == c[3]).then(|| tok.range())
        })
        .collect()
}

pub fn content_hash(text: &str) -> String {
    blake3::hash(text.as_bytes()).to_hex()[..16].to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_plain_mentions() {
        let t = "---\ntitle: Théano\n---\nTheano arrive. [[theano|Théano]] `Théano`\n\
                 Théanos ne compte pas; [x](théano.md) non plus.\n\
                 La demeure De La Peyre, ou la demeure.\n";
        let found: Vec<&str> = mentions(t, &["Théano", "La demeure De La Peyre", "la demeure"])
            .into_iter()
            .map(|r| &t[r])
            .collect();
        assert_eq!(found, ["Theano", "La demeure De La Peyre", "la demeure"]);
    }

    #[test]
    fn parses_links_and_skips_code() {
        let t = "See [[theano|Théano]] and ![[plan#Rez]].\n`[[nope]]`\n```\n[[nope2]]\n```\n[[ police ]]";
        let ls = links(t);
        let targets: Vec<_> = ls.iter().map(|l| l.target.as_str()).collect();
        assert_eq!(targets, ["theano", "plan", "police"]);
        assert_eq!(ls[0].alias.as_deref(), Some("Théano"));
        assert!(ls[1].embed);
        assert_eq!(ls[1].heading.as_deref(), Some("Rez"));
        assert_eq!(&t[ls[2].target_span.clone()], "police");
    }

    #[test]
    fn code_lookup_between_and_after_spans() {
        let t = "`a` [[x]] `b`\n```\n[[no]]\n```\n[[y]] ``c [[no2]]`` [[z]]\n~~~\n[[open]]";
        let targets: Vec<_> = links(t).into_iter().map(|l| l.target).collect();
        assert_eq!(targets, ["x", "y", "z"]);
        let (ls, hs) = links_and_headings("# T\n[[a]]\n```\n# no\n```\n");
        assert_eq!(ls.len(), 1);
        assert_eq!(hs.len(), 1);
    }

    #[test]
    fn splits_frontmatter() {
        let t = "---\ntitle: X\n---\nbody";
        let (y, _, b) = split_frontmatter(t).unwrap();
        assert_eq!(y, "title: X\n");
        assert_eq!(&t[b..], "body");
        assert!(split_frontmatter("no fm").is_none());
    }

    #[test]
    fn headings_outside_code() {
        let h = headings("# A\n```\n# no\n```\n## B ##\n#nope\n");
        assert_eq!(h.len(), 2);
        assert_eq!(h[1].text, "B");
        assert_eq!(h[1].line, 4);
    }

    #[test]
    fn slugs() {
        assert_eq!(slugify("Théano Papadopoulou"), "theano-papadopoulou");
        assert_eq!(slugify("4. Cabinet d'avocats"), "4-cabinet-d-avocats");
        assert_eq!(slugify("!!"), "untitled");
    }

    #[test]
    fn set_key_in_place() {
        let t = "---\ntitle: A\ngeo:\n  - 1\n  - 2\ntags: [x]\n---\nbody\n";
        let v = serde_json::json!([48.8, 2.2]);
        let out = set_frontmatter_key(t, "geo", Some(&v));
        assert_eq!(
            out,
            "---\ntitle: A\ngeo: [48.8,2.2]\ntags: [x]\n---\nbody\n"
        );
        let out = set_frontmatter_key(&out, "status", Some(&serde_json::json!("played")));
        assert!(out.contains("tags: [x]\nstatus: \"played\"\n---"));
        let out = set_frontmatter_key(&out, "geo", None);
        assert_eq!(
            out,
            "---\ntitle: A\ntags: [x]\nstatus: \"played\"\n---\nbody\n"
        );
        assert_eq!(
            set_frontmatter_key("body", "a", Some(&serde_json::json!(1))),
            "---\na: 1\n---\nbody"
        );
    }

    #[test]
    fn rewrites_refs() {
        let keys: HashSet<String> = ["next".into(), "places".into()].into();
        let t = "---\ntitle: police\nnext: [police, other]\nplaces:\n  - \"police/sub\"\n  - {to: police, label: x}\n---\nGo [[police|the cops]] or [[police/audition]] not [[policeman]].\n";
        let (out, n) = rewrite_refs(t, "police", "commissariat", &keys);
        assert_eq!(n, 5);
        assert!(out.contains("title: police\n"));
        assert!(out.contains("next: [commissariat, other]"));
        assert!(out.contains("- \"commissariat/sub\""));
        assert!(out.contains("{to: commissariat, label: x}"));
        assert!(
            out.contains(
                "[[commissariat|the cops]] or [[commissariat/audition]] not [[policeman]]"
            )
        );
    }
}
