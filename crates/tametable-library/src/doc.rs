//! Books as documents. A book is cut along its table of contents into
//! sections of a few pages each; a section is composed into one Markdown
//! text (the pages one after the other, the TOC's sub-entries as headings)
//! that the UI opens like a record, read-only.
//!
//! Pure functions over units and the TOC; nothing here touches the disk.

use crate::toc::TocEntry;
use crate::units::{Method, Unit};
use serde::{Deserialize, Serialize};

/// The longest section, in pages. A longer chapter gives way to its
/// sub-sections, or is split in parts.
pub const MAX_PAGES: usize = 15;

/// A sub-entry of the TOC shown as a heading inside a section.
#[derive(Debug, Clone, PartialEq)]
pub struct Heading {
    /// Index of the unit it starts on.
    pub unit: usize,
    pub title: String,
    /// Markdown level (2 for a direct child).
    pub level: usize,
}

/// One document of a book: units `first..=last`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DocSection {
    /// Stable within the book: a record-like id is `book:<book>/<slug>`.
    pub slug: String,
    pub title: String,
    /// Titles of the enclosing chapters, outermost first.
    pub path: Vec<String>,
    pub level: u8,
    pub first: usize,
    pub last: usize,
    pub first_loc: String,
    pub last_loc: String,
    /// The section's own title as the pages print it, dropped from the
    /// first page (the header shows it).
    #[serde(skip)]
    pub own: Option<String>,
    #[serde(skip)]
    pub headings: Vec<Heading>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PageMark {
    pub loc: String,
    /// 0-based line of the composed text where the page starts.
    pub line: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct Composed {
    pub text: String,
    pub pages: Vec<PageMark>,
}

struct Node {
    e: usize,
    last: usize,
    children: Vec<Node>,
}

/// Cut a book of `locs` units into sections along `toc` (which must be in
/// book order, starts known: see `toc::keep_known`). Pages before the first
/// entry are "Front matter"; a book without a TOC is cut in plain chunks.
/// `page_offset` only serves the titles of those chunks.
pub fn sections(
    toc: &[TocEntry],
    locs: &[String],
    max: usize,
    page_offset: i64,
) -> Vec<DocSection> {
    if locs.is_empty() {
        return vec![];
    }
    let max = max.max(1);
    let entries: Vec<(usize, &TocEntry)> = toc
        .iter()
        .filter_map(|e| locs.iter().position(|l| *l == e.start).map(|i| (i, e)))
        .collect();
    let mut out = Vec::new();
    let mut b = Builder {
        locs,
        max,
        out: &mut out,
    };
    if entries.is_empty() {
        let label = |i: usize| page_label(&locs[i], page_offset);
        b.chunks(
            0,
            locs.len() - 1,
            &|a, z| format!("Pages {}–{}", label(a), label(z)),
            false,
            1,
            &[],
            None,
            &[],
        );
    } else {
        if entries[0].0 > 0 {
            b.chunks(
                0,
                entries[0].0 - 1,
                &|_, _| "Front matter".into(),
                true,
                1,
                &[],
                None,
                &[],
            );
        }
        let mut pos = 0;
        let end = locs.len() - 1;
        // entries before a shallower one are roots too: parse until all are read
        while pos < entries.len() {
            let floor = entries[pos].1.level.saturating_sub(1);
            for n in parse(&entries, &mut pos, floor, end) {
                b.emit(&n, &entries, &[]);
            }
        }
    }
    assign_slugs(&mut out);
    out
}

fn page_label(loc: &str, offset: i64) -> String {
    loc.parse::<i64>()
        .map(|n| (n - offset).to_string())
        .unwrap_or_else(|_| loc.to_string())
}

fn parse(entries: &[(usize, &TocEntry)], pos: &mut usize, floor: u8, end: usize) -> Vec<Node> {
    let mut out = Vec::new();
    while *pos < entries.len() && entries[*pos].1.level > floor {
        let e = *pos;
        *pos += 1;
        let children = parse(entries, pos, entries[e].1.level, end);
        let next = entries.get(*pos).map_or(end + 1, |n| n.0);
        let last = next.saturating_sub(1).max(entries[e].0);
        out.push(Node { e, last, children });
    }
    out
}

struct Builder<'a> {
    locs: &'a [String],
    max: usize,
    out: &'a mut Vec<DocSection>,
}

impl Builder<'_> {
    fn emit(&mut self, n: &Node, entries: &[(usize, &TocEntry)], path: &[String]) {
        let (first, e) = entries[n.e];
        let title = |_: usize, _: usize| e.title.clone();
        if n.last - first < self.max || n.children.is_empty() {
            let mut headings = Vec::new();
            flatten(&n.children, entries, 2, &mut headings);
            self.chunks(
                first,
                n.last,
                &title,
                true,
                e.level,
                path,
                Some(&e.title),
                &headings,
            );
            return;
        }
        let child_first = entries[n.children[0].e].0;
        if child_first > first {
            self.chunks(
                first,
                child_first - 1,
                &title,
                true,
                e.level,
                path,
                Some(&e.title),
                &[],
            );
        }
        let mut inner = path.to_vec();
        inner.push(e.title.clone());
        for c in &n.children {
            self.emit(c, entries, &inner);
        }
    }

    /// Units `a..=z` as sections of at most `max` pages.
    #[allow(clippy::too_many_arguments)]
    fn chunks(
        &mut self,
        a: usize,
        z: usize,
        title: &dyn Fn(usize, usize) -> String,
        numbered: bool,
        level: u8,
        path: &[String],
        own: Option<&str>,
        headings: &[Heading],
    ) {
        let parts = (z - a + 1).div_ceil(self.max);
        for k in 0..parts {
            let first = a + k * self.max;
            let last = (first + self.max - 1).min(z);
            let base = title(first, last);
            self.out.push(DocSection {
                slug: String::new(),
                title: if parts > 1 && numbered {
                    format!("{base} ({}/{parts})", k + 1)
                } else {
                    base
                },
                path: path.to_vec(),
                level,
                first,
                last,
                first_loc: self.locs[first].clone(),
                last_loc: self.locs[last].clone(),
                own: own.filter(|_| k == 0).map(String::from),
                headings: headings
                    .iter()
                    .filter(|h| (first..=last).contains(&h.unit))
                    .cloned()
                    .collect(),
            });
        }
    }
}

fn flatten(nodes: &[Node], entries: &[(usize, &TocEntry)], level: usize, out: &mut Vec<Heading>) {
    for n in nodes {
        let (unit, e) = entries[n.e];
        out.push(Heading {
            unit,
            title: e.title.clone(),
            level: level.min(6),
        });
        flatten(&n.children, entries, level + 1, out);
    }
}

fn assign_slugs(out: &mut [DocSection]) {
    let mut used = std::collections::HashSet::new();
    for s in out {
        let mut base: String = tametable_core::markdown::slugify(&s.title)
            .chars()
            .take(48)
            .collect();
        while base.ends_with('-') {
            base.pop();
        }
        if base.is_empty() {
            base = "section".into();
        }
        let mut slug = base.clone();
        let mut n = 2;
        while !used.insert(slug.clone()) {
            slug = format!("{base}-{n}");
            n += 1;
        }
        s.slug = slug;
    }
}

/// The section that holds unit `idx`; the later one when two share a page.
pub fn section_of(sections: &[DocSection], idx: usize) -> Option<&DocSection> {
    sections
        .iter()
        .rev()
        .find(|s| s.first <= idx && idx <= s.last)
}

/// The text of the section's pages as one Markdown document.
///
/// `prose` is for pages read off a layout (PDF, OCR): there the printed page
/// number goes, paragraphs a column break cut in two go back together, and
/// the short unpunctuated lines that stand over a paragraph become headings
/// (one level under the TOC heading above them). Markdown sources keep
/// their own structure.
pub fn compose(units: &[Unit], sec: &DocSection, prose: bool) -> Composed {
    /// Marks a heading the TOC put there, which keeps its level.
    const TOC: char = '\u{1}';
    // the level of the last heading, for the titles found in the text
    let mut level = 1;
    let mut paged: Vec<(String, Vec<String>)> = Vec::new();
    let pages_of = units
        .iter()
        .enumerate()
        .skip(sec.first)
        .take(sec.last + 1 - sec.first);
    for (idx, u) in pages_of {
        // Pages read off the page layout already come as paragraphs and
        // titles; those OCR read are plain text, and get the guessing.
        let guess = prose && u.method == Method::Ocr;
        let mut paras: Vec<String> = u
            .text
            .split("\n\n")
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .flat_map(split_heading_line)
            .collect();
        if guess {
            drop_page_number(&mut paras);
        }
        if idx == sec.first
            && let Some(own) = &sec.own
        {
            if let Some((i, n)) = find_title(&paras, own, 3) {
                paras.drain(i..i + n);
            } else if prose && let Some((i, rest)) = find_title_prefix(&paras, own, 3) {
                paras[i] = rest;
            }
        }
        for h in sec.headings.iter().filter(|h| h.unit == idx) {
            let md = format!("{TOC}{} {}", "#".repeat(h.level), h.title);
            if let Some((i, n)) = find_title(&paras, &h.title, paras.len()) {
                paras.splice(i..i + n, [md]);
            } else if prose
                && let Some((i, rest)) = find_title_prefix(&paras, &h.title, paras.len())
            {
                paras.splice(i..=i, [md, rest]);
            } else {
                paras.insert(0, md);
            }
        }
        if guess {
            paras = join_cut_paragraphs(paras);
            promote_titles(&mut paras, &mut level);
        }
        paged.push((u.loc.clone(), paras));
    }
    // The titles found in the pages sit one level under the section's own
    // (the TOC's sub-entries are `##`): the shallowest of them is `##` too.
    let depth = |p: &str| p.chars().take_while(|&c| c == '#').count();
    let shallowest = paged
        .iter()
        .flat_map(|(_, ps)| ps)
        .filter(|p| p.starts_with('#'))
        .map(|p| depth(p))
        .min();
    let mut lines: Vec<String> = Vec::new();
    let mut pages = Vec::new();
    for (loc, paras) in paged {
        let paras: Vec<String> = paras
            .into_iter()
            .map(|p| match (p.strip_prefix(TOC), shallowest) {
                (Some(toc), _) => toc.to_string(),
                (None, Some(min)) if p.starts_with('#') => {
                    let d = (2 + depth(&p) - min).min(6);
                    format!("{}{}", "#".repeat(d), &p[depth(&p)..])
                }
                _ => p,
            })
            .collect();
        // an empty page points at where the next one starts
        let start = if lines.is_empty() { 0 } else { lines.len() + 1 };
        pages.push(PageMark { loc, line: start });
        if paras.is_empty() {
            continue;
        }
        if !lines.is_empty() {
            lines.push(String::new());
        }
        lines.extend(paras.join("\n\n").split('\n').map(String::from));
    }
    let mut text = lines.join("\n");
    text.push('\n');
    Composed { text, pages }
}

/// The printed page number, a paragraph of digits alone at the top or the
/// bottom of the page: the margin shows the page already.
fn drop_page_number(paras: &mut Vec<String>) {
    let folio = |p: &String| p.len() <= 4 && p.chars().all(|c| c.is_ascii_digit());
    if paras.last().is_some_and(folio) {
        paras.pop();
    }
    if paras.first().is_some_and(folio) {
        paras.remove(0);
    }
}

/// Short words a title does not end on: a line ending with one was cut.
const OPEN_WORDS: &[&str] = &[
    "à", "au", "aux", "de", "des", "du", "d", "en", "et", "la", "le", "les", "l", "ou", "par",
    "pour", "sur", "un", "une", "dans", "avec", "que", "qui", "son", "sa", "ses", "leur", "leurs",
    "ce", "ces", "cet", "cette", "mon", "ma", "mes", "ton", "ta", "tes", "notre", "nos", "votre",
    "vos", "se", "ne", "pas", "plus", "il", "elle", "ils", "elles", "on", "nous", "vous", "dont",
    "où", "y", "est", "sont", "the", "of", "and", "a", "an", "to", "in",
];

/// A plain paragraph (not a heading, a list or an escaped line).
fn is_text(p: &str) -> bool {
    !p.starts_with(['#', '\\', '-'])
}

/// Long enough, and ending like a sentence: a paragraph of prose.
fn is_prose(p: &str) -> bool {
    let n = p.chars().count();
    n >= 80 || (n >= 40 && p.ends_with(crate::clean::ENDERS))
}

/// A title as the page prints it: one short line, a capital first, no
/// sentence punctuation at the end and no word left hanging.
fn looks_like_title(p: &str) -> bool {
    let n = p.chars().count();
    let last_word = p
        .rsplit(|c: char| !c.is_alphabetic())
        .find(|w| !w.is_empty())
        .unwrap_or("");
    let words: Vec<&str> = p.split_whitespace().collect();
    // `Durée : 1 minute`, a field of a stat block (but `Le mentor : Barduk`)
    let field = p
        .split_once(" : ")
        .is_some_and(|(_, v)| !v.starts_with(char::is_uppercase));
    // `Mage immoral 8`: a page number or a note call came along
    let number = words
        .iter()
        .skip(1)
        .any(|w| w.chars().all(|c| c.is_ascii_digit()));
    // `KaPor`, `Le#2565`: words mixed up by the layout or a watermark
    let garbled = p.contains(['#', '@', '|'])
        || words.iter().any(|w| {
            w.chars()
                .zip(w.chars().skip(1))
                .any(|(a, b)| a.is_lowercase() && b.is_uppercase())
        });
    // `etc. ! Vous pouvez`: a sentence ends inside
    let sentence = [". ", "! ", "? ", "; "].iter().any(|s| p.contains(s));
    (3..=60).contains(&n)
        && is_text(p)
        && !p.contains('\n')
        && words.len() <= 8
        && !(field || number || garbled || sentence)
        && p.starts_with(|c: char| c.is_uppercase())
        && !p.ends_with(|c: char| crate::clean::ENDERS.contains(&c) || matches!(c, ',' | '(' | '«'))
        && !OPEN_WORDS.contains(&last_word.to_lowercase().as_str())
}

/// A paragraph that stops on a lower-case word with no punctuation goes on
/// in the next one, which a column or a frame put apart (`…l’esprit du` /
/// `Simulacre et ainsi…`).
fn join_cut_paragraphs(paras: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::with_capacity(paras.len());
    for p in paras {
        if let Some(prev) = out.last_mut()
            && is_text(prev)
            && !prev.contains('\n')
            && prev.chars().count() >= 60
            && prev.ends_with(|c: char| c.is_lowercase() || c == ',')
            && is_text(&p)
            && p.starts_with(char::is_alphabetic)
            && is_prose(&p)
        {
            prev.push(' ');
            prev.push_str(&p);
        } else {
            out.push(p);
        }
    }
    out
}

/// Titles over a paragraph of prose become headings, one level under the
/// last heading (`level`, carried from page to page).
fn promote_titles(paras: &mut [String], level: &mut usize) {
    for i in 0..paras.len() {
        let p = &paras[i];
        if p.starts_with('#') {
            *level = p.chars().take_while(|&c| c == '#').count();
        } else if looks_like_title(p)
            && paras
                .get(i + 1)
                .is_some_and(|n| is_prose(n) || n.starts_with("- "))
        {
            paras[i] = format!("{} {p}", "#".repeat((*level + 1).min(6)));
        }
    }
}

/// A title the PDF glued to the words after it (`La nature des Nephilim Le
/// Ka`): the paragraph's index and what follows the title.
fn find_title_prefix(paras: &[String], title: &str, within: usize) -> Option<(usize, String)> {
    let want = key(title);
    if want.is_empty() {
        return None;
    }
    for (i, p) in paras.iter().enumerate().take(within) {
        if !key(p).starts_with(&want) {
            continue;
        }
        for (at, _) in p.match_indices(char::is_whitespace) {
            let k = key(&p[..at]);
            if k == want {
                let rest = p[at..].trim();
                return (!rest.is_empty()).then(|| (i, rest.to_string()));
            }
            if k.len() > want.len() {
                break;
            }
        }
    }
    None
}

/// A Markdown heading glued to the text below it is a paragraph of its own.
fn split_heading_line(p: &str) -> Vec<String> {
    match p.split_once('\n') {
        Some((head, rest)) if head.starts_with('#') => {
            vec![head.to_string(), rest.trim().to_string()]
        }
        _ => vec![p.to_string()],
    }
}

/// Letters and digits only, folded: titles compare regardless of case,
/// accents, `#` marks and spacing.
fn key(s: &str) -> String {
    deunicode::deunicode(s)
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Where `title` stands among the paragraphs: a run of up to three (a long
/// title wraps), looking only at the first `within`. `(index, count)`.
fn find_title(paras: &[String], title: &str, within: usize) -> Option<(usize, usize)> {
    let want = key(title);
    if want.is_empty() {
        return None;
    }
    for i in 0..paras.len().min(within) {
        let mut acc = String::new();
        for (k, p) in paras.iter().enumerate().skip(i).take(3) {
            acc.push_str(&key(p));
            if acc == want {
                return Some((i, k - i + 1));
            }
            if acc.len() >= want.len() {
                break;
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::Method;

    fn e(title: &str, level: u8, start: usize) -> TocEntry {
        TocEntry {
            title: title.into(),
            level,
            start: start.to_string(),
        }
    }

    fn locs(n: usize) -> Vec<String> {
        (1..=n).map(|i| i.to_string()).collect()
    }

    fn summary(s: &[DocSection]) -> Vec<(&str, usize, usize)> {
        s.iter()
            .map(|s| (s.title.as_str(), s.first, s.last))
            .collect()
    }

    #[test]
    fn front_matter_and_flat_chapters() {
        let toc = [e("Le Feu", 1, 4), e("L’Eau", 1, 9)];
        let s = sections(&toc, &locs(12), 15, 0);
        assert_eq!(
            summary(&s),
            [("Front matter", 0, 2), ("Le Feu", 3, 7), ("L’Eau", 8, 11)]
        );
        assert_eq!(s[1].slug, "le-feu");
        assert_eq!(
            (s[1].first_loc.as_str(), s[1].last_loc.as_str()),
            ("4", "8")
        );
    }

    #[test]
    fn a_long_chapter_gives_way_to_its_children() {
        let toc = [
            e("Règles", 1, 1),
            e("Combat", 2, 3),
            e("Magie", 2, 12),
            e("Sorts", 3, 14),
        ];
        let s = sections(&toc, &locs(30), 15, 0);
        assert_eq!(
            summary(&s),
            [
                ("Règles", 0, 1),
                ("Combat", 2, 10),
                ("Magie", 11, 12),
                ("Sorts (1/2)", 13, 27),
                ("Sorts (2/2)", 28, 29),
            ]
        );
        assert_eq!(s[0].path, Vec::<String>::new());
        assert_eq!(s[1].path, ["Règles"]);
        assert_eq!(s[3].path, ["Règles", "Magie"]);
        // only the first part carries the title line to drop
        assert!(s[3].own.is_some() && s[4].own.is_none());
    }

    #[test]
    fn short_chapters_keep_children_as_headings() {
        let toc = [e("Règles", 1, 1), e("Combat", 2, 2), e("Armes", 3, 3)];
        let s = sections(&toc, &locs(5), 15, 0);
        assert_eq!(s.len(), 1);
        let h: Vec<_> = s[0]
            .headings
            .iter()
            .map(|h| (h.title.as_str(), h.level))
            .collect();
        assert_eq!(h, [("Combat", 2), ("Armes", 3)]);
    }

    #[test]
    fn no_toc_is_cut_in_chunks_with_printed_pages() {
        let s = sections(&[], &locs(20), 15, 2);
        assert_eq!(
            summary(&s),
            [("Pages -1–13", 0, 14), ("Pages 14–18", 15, 19)]
        );
        assert!(s[0].slug.starts_with("pages"));
        // a long front matter is numbered too
        let s = sections(&[e("A", 1, 20)], &locs(20), 15, 0);
        assert_eq!(s[0].title, "Front matter (1/2)");
        assert_eq!(s[1].title, "Front matter (2/2)");
    }

    #[test]
    fn same_page_entries_and_duplicate_titles() {
        let toc = [
            e("A", 1, 1),
            e("A", 1, 1),
            e("Intro", 1, 3),
            e("Intro", 1, 5),
        ];
        let s = sections(&toc, &locs(6), 15, 0);
        let slugs: Vec<_> = s.iter().map(|s| s.slug.as_str()).collect();
        assert_eq!(slugs, ["a", "a-2", "intro", "intro-2"]);
        // a page two sections share belongs to the later one
        assert_eq!(section_of(&s, 0).unwrap().slug, "a-2");
        assert_eq!(section_of(&s, 5).unwrap().slug, "intro-2");
    }

    fn unit(loc: &str, text: &str) -> Unit {
        Unit {
            loc: loc.into(),
            text: text.into(),
            method: Method::Extracted,
            flag: None,
        }
    }

    fn ocr(loc: &str, text: &str) -> Unit {
        Unit {
            method: Method::Ocr,
            ..unit(loc, text)
        }
    }

    #[test]
    fn compose_places_headings_and_page_lines() {
        let units = vec![
            unit(
                "1",
                "LE FEU\n\nPremier paragraphe.\n\nPOUVOIRS\nDU FEU\n\nSuite.",
            ),
            unit("2", ""),
            unit("3", "Page trois."),
        ];
        let toc = [
            e("Le Feu", 1, 1),
            e("Pouvoirs du Feu", 2, 1),
            e("Braises", 2, 3),
        ];
        let s = sections(&toc, &locs(3), 15, 0);
        assert_eq!(s.len(), 1);
        let c = compose(&units, &s[0], false);
        assert_eq!(
            c.text,
            "Premier paragraphe.\n\n## Pouvoirs du Feu\n\nSuite.\n\n## Braises\n\nPage trois.\n"
        );
        let marks: Vec<_> = c.pages.iter().map(|p| (p.loc.as_str(), p.line)).collect();
        // the empty page points where page 3 starts
        assert_eq!(marks, [("1", 0), ("2", 6), ("3", 6)]);
        assert_eq!(c.text.lines().nth(6), Some("## Braises"));
    }

    #[test]
    fn compose_a_wrapped_title_and_markdown_sources() {
        let units = vec![
            unit("a", "# Le Feu\nbrûle"),
            unit("b", "# Autre\nencore"),
            unit("c", "LES SOCIÉTÉS\n\nSECRÈTES\n\nTexte."),
        ];
        let toc = [
            TocEntry {
                title: "Le Feu".into(),
                level: 1,
                start: "a".into(),
            },
            TocEntry {
                title: "Autre".into(),
                level: 2,
                start: "b".into(),
            },
            TocEntry {
                title: "Les sociétés secrètes".into(),
                level: 2,
                start: "c".into(),
            },
        ];
        let l: Vec<String> = ["a", "b", "c"].map(String::from).to_vec();
        let s = sections(&toc, &l, 15, 0);
        let c = compose(&units, &s[0], false);
        assert_eq!(
            c.text,
            "brûle\n\n## Autre\n\nencore\n\n## Les sociétés secrètes\n\nTexte.\n"
        );
    }

    #[test]
    fn compose_prose_pages() {
        let long = "Les Nephilim sont des êtres immatériels faits des champs magiques qui animent la Terre.";
        let units = vec![
            ocr(
                "32",
                &format!(
                    "32\n\nLa nature des Nephilim Le Ka\n\n{long}\n\n\
                     Lors de chaque incarnation, le Nephilim peut accéder à l’esprit du\n\n\
                     Simulacre et ainsi augmenter ses connaissances en puisant dans sa mémoire.\n\n\
                     La vision-Ka\n\n{long}\n\n\
                     Guy Debord, La Société du spectacle\n\n… Fin des années 2010…"
                ),
            ),
            ocr(
                "33",
                &format!("Les Sciences occultes\n\n- Alchimie\n- Magie\n\n{long}\n\n33"),
            ),
        ];
        let toc = [e("La nature des Nephilim", 1, 32)];
        let l: Vec<String> = ["32", "33"].map(String::from).to_vec();
        let s = sections(&toc, &l, 15, 0);
        let c = compose(&units, &s[0], true);
        assert_eq!(
            c.text,
            format!(
                "## Le Ka\n\n{long}\n\n\
                 Lors de chaque incarnation, le Nephilim peut accéder à l’esprit du \
                 Simulacre et ainsi augmenter ses connaissances en puisant dans sa mémoire.\n\n\
                 ## La vision-Ka\n\n{long}\n\n\
                 Guy Debord, La Société du spectacle\n\n… Fin des années 2010…\n\n\
                 ## Les Sciences occultes\n\n- Alchimie\n- Magie\n\n{long}\n"
            )
        );
        let marks: Vec<_> = c.pages.iter().map(|p| (p.loc.as_str(), p.line)).collect();
        assert_eq!(marks, [("32", 0), ("33", 14)]);
        // the same pages as a Markdown source are left alone
        let c = compose(&units, &s[0], false);
        assert!(c.text.starts_with("32\n\nLa nature des Nephilim Le Ka\n"));
    }

    #[test]
    fn compose_layout_pages_keep_their_titles() {
        // titles come from the extractor at its own levels: the shallowest
        // of them is `##`, the TOC's sub-entries keep the TOC's level
        let units = vec![
            unit(
                "1",
                "## Le Feu\n\n### Le Ka\n\nTexte du Ka.\n\n#### Détail\n\nUn Détail.\n\n7\n\nQuelques mots d’une ligne",
            ),
            unit("2", "### La vision\n\nSuite."),
        ];
        let toc = [e("Le Feu", 1, 1), e("Braises", 2, 2)];
        let s = sections(&toc, &locs(2), 15, 0);
        let c = compose(&units, &s[0], true);
        assert_eq!(
            c.text,
            "## Le Ka\n\nTexte du Ka.\n\n### Détail\n\nUn Détail.\n\n7\n\n\
             Quelques mots d’une ligne\n\n## Braises\n\n## La vision\n\nSuite.\n"
        );
    }
}
