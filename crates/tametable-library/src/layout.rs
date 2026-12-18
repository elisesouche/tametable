//! PDF pages to Markdown through their layout.
//!
//! `pdftotext` gives the words in some reading order and nothing else. The
//! PDF knows much more: where every line sits, in which font and at which
//! size. `pdftohtml -xml` reports it, and this module turns it into text
//! that reads like the book:
//!
//! - columns and frames are cut apart (XY-cut), so the reading order holds;
//! - a first-line indent, a gap or a short last line start a paragraph; the
//!   others are joined, and words hyphenated at a line end are mended;
//! - titles are the lines in a larger face (and short bold lines), with a
//!   level per size; stat lines (`Durée : 1 minute`) are not titles;
//! - page numbers, running heads and watermarks are dropped;
//! - drop caps go back on their word, bullets (Wingdings too) become list
//!   items, bold and italic are kept.
//!
//! Everything here is deterministic and works on the text as printed: no
//! word is added, changed or guessed.

use crate::clean::{BULLETS, ENDERS, KEEP_HYPHEN_BEFORE, escape_markdown};
use anyhow::{Context, bail};
use regex::Regex;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::process::Command;

/// The pages of a PDF as `(page number, Markdown)`, scanned pages empty.
pub fn extract(src: &Path, strip: &[Regex]) -> anyhow::Result<Vec<(String, String)>> {
    let out = Command::new("pdftohtml")
        .args(["-xml", "-i", "-q", "-hidden", "-enc", "UTF-8", "-stdout"])
        .arg(src)
        .output()
        .context("running pdftohtml (install poppler-utils)")?;
    if !out.status.success() {
        bail!(
            "pdftohtml failed on {}: {}",
            src.display(),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    let pages = convert(&String::from_utf8_lossy(&out.stdout), strip);
    if pages.is_empty() {
        bail!("pdftohtml found no page in {}", src.display());
    }
    Ok(pages)
}

/// The XML of `pdftohtml -xml` to pages of Markdown.
pub fn convert(xml: &str, strip: &[Regex]) -> Vec<(String, String)> {
    let mut doc = parse(xml);
    let body = body_size(&doc);
    prepare(&mut doc, body, strip);
    let laid: Vec<Vec<Vec<Line>>> = doc
        .pages
        .iter()
        .map(|p| layout_page(p, body, &doc.styles))
        .collect();
    let heads = heading_styles(&laid, &doc.styles, body);
    doc.pages
        .iter()
        .zip(laid)
        .map(|(p, blocks)| (p.number.clone(), render_page(blocks, &heads, body)))
        .collect()
}

// ---------------------------------------------------------------- parsing

#[derive(Debug, Clone)]
struct Span {
    text: String,
    bold: bool,
    italic: bool,
}

/// A font as the PDF names it: what two lines must share to be "the same
/// style".
#[derive(Debug, Clone, PartialEq)]
struct Style {
    size: f32,
    family: String,
}

#[derive(Debug, Clone)]
struct Line {
    top: f32,
    left: f32,
    width: f32,
    height: f32,
    size: f32,
    style: usize,
    spans: Vec<Span>,
}

impl Line {
    fn right(&self) -> f32 {
        self.left + self.width
    }
    fn bottom(&self) -> f32 {
        self.top + self.height
    }
    fn text(&self) -> String {
        self.spans.iter().map(|s| s.text.as_str()).collect()
    }
    fn all_bold(&self) -> bool {
        let mut any = false;
        for s in &self.spans {
            if s.text.trim().is_empty() {
                continue;
            }
            if !s.bold {
                return false;
            }
            any = true;
        }
        any
    }
}

struct Page {
    number: String,
    height: f32,
    lines: Vec<Line>,
}

struct Doc {
    pages: Vec<Page>,
    styles: Vec<Style>,
}

struct Font {
    style: usize,
    bold: bool,
    italic: bool,
    /// Wingdings and the like: its glyphs are bullets.
    symbol: bool,
}

fn parse(xml: &str) -> Doc {
    let re_page = Regex::new(r#"<page number="(\d+)"[^>]*?height="([\d.]+)" width="([\d.]+)""#)
        .expect("page regex");
    let re_font =
        Regex::new(r#"<fontspec id="(\d+)" size="(-?\d+)" family="([^"]*)""#).expect("font regex");
    let re_text = Regex::new(
        r#"^<text top="(-?\d+)" left="(-?\d+)" width="(\d+)" height="(\d+)" font="(\d+)">(.*)</text>"#,
    )
    .expect("text regex");

    let mut styles: Vec<Style> = Vec::new();
    let mut fonts: HashMap<usize, Font> = HashMap::new();
    let mut pages: Vec<Page> = Vec::new();
    for raw in xml.lines() {
        let line = raw.trim_start();
        if let Some(c) = re_page.captures(line) {
            pages.push(Page {
                number: c[1].to_string(),
                height: c[2].parse().unwrap_or(0.0),
                lines: Vec::new(),
            });
        } else if let Some(c) = re_font.captures(line) {
            let id: usize = c[1].parse().unwrap_or(0);
            let size: f32 = c[2].parse().unwrap_or(0.0);
            // "ABCDEF+Name": drop the subset tag
            let full = c[3].to_string();
            let family = full.rsplit('+').next().unwrap_or(&full).to_string();
            let lower = family.to_lowercase();
            let style = match styles
                .iter()
                .position(|s| s.size == size && s.family == family)
            {
                Some(i) => i,
                None => {
                    styles.push(Style {
                        size,
                        family: family.clone(),
                    });
                    styles.len() - 1
                }
            };
            fonts.insert(
                id,
                Font {
                    style,
                    bold: lower.contains("bold") || lower.contains("black"),
                    italic: lower.contains("italic") || lower.contains("oblique"),
                    symbol: ["wingdings", "dingbats", "symbol"]
                        .iter()
                        .any(|s| lower.contains(s)),
                },
            );
        } else if let Some(c) = re_text.captures(line)
            && let Some(page) = pages.last_mut()
        {
            let font = fonts.get(&c[5].parse().unwrap_or(usize::MAX));
            let Some(font) = font else { continue };
            let mut spans = spans_of(&c[6], font);
            if font.symbol {
                // a bullet glyph: whatever the character, it is a bullet
                if spans.iter().any(|s| !s.text.trim().is_empty()) {
                    spans = vec![Span {
                        text: "•".into(),
                        bold: false,
                        italic: false,
                    }];
                }
            }
            if spans.iter().all(|s| s.text.trim().is_empty()) {
                continue;
            }
            page.lines.push(Line {
                top: c[1].parse().unwrap_or(0.0),
                left: c[2].parse().unwrap_or(0.0),
                width: c[3].parse().unwrap_or(0.0),
                height: c[4].parse().unwrap_or(0.0),
                size: styles[font.style].size,
                style: font.style,
                spans,
            });
        }
    }
    Doc { pages, styles }
}

/// The inline markup of one `<text>` (`<b>`, `<i>`, `<a>`) as spans.
fn spans_of(inner: &str, font: &Font) -> Vec<Span> {
    let mut out: Vec<Span> = Vec::new();
    let (mut bold, mut italic) = (font.bold, font.italic);
    let mut rest = inner;
    let mut push = |text: &str, bold: bool, italic: bool| {
        let text = decode(text);
        if !text.is_empty() {
            out.push(Span { text, bold, italic });
        }
    };
    while let Some(p) = rest.find('<') {
        push(&rest[..p], bold, italic);
        let Some(q) = rest[p..].find('>') else {
            rest = "";
            break;
        };
        match &rest[p + 1..p + q] {
            "b" => bold = true,
            "/b" => bold = font.bold,
            "i" => italic = true,
            "/i" => italic = font.italic,
            _ => {}
        }
        rest = &rest[p + q + 1..];
    }
    push(rest, bold, italic);
    out
}

/// XML entities, ligatures and the spaces PDFs use.
fn decode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(p) = rest.find('&') {
        out.push_str(&rest[..p]);
        let tail = &rest[p..];
        let Some(end) = tail.find(';').filter(|&e| e <= 8) else {
            out.push('&');
            rest = &tail[1..];
            continue;
        };
        let ent = &tail[1..end];
        let ch = match ent {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some('\u{a0}'),
            _ => ent
                .strip_prefix("#x")
                .and_then(|h| u32::from_str_radix(h, 16).ok())
                .or_else(|| ent.strip_prefix('#').and_then(|d| d.parse().ok()))
                .and_then(char::from_u32),
        };
        match ch {
            Some(c) => out.push(c),
            None => out.push_str(&tail[..=end]),
        }
        rest = &tail[end + 1..];
    }
    out.push_str(rest);
    let mut text = String::with_capacity(out.len());
    for c in out.chars() {
        match c {
            '\u{00AD}' | '\u{200B}' | '\u{FEFF}' => {}
            '\u{00A0}' | '\u{202F}' | '\u{2009}' | '\u{2007}' => text.push(' '),
            'ﬀ' => text.push_str("ff"),
            'ﬁ' => text.push_str("fi"),
            'ﬂ' => text.push_str("fl"),
            'ﬃ' => text.push_str("ffi"),
            'ﬄ' => text.push_str("ffl"),
            'ﬅ' | 'ﬆ' => text.push_str("st"),
            c if c.is_control() => {}
            c => text.push(c),
        }
    }
    text
}

// ------------------------------------------------------------ preparation

/// The size most of the book is set in (by characters).
fn body_size(doc: &Doc) -> f32 {
    let mut chars: HashMap<i32, usize> = HashMap::new();
    for l in doc.pages.iter().flat_map(|p| &p.lines) {
        let n = l.text().chars().filter(|c| !c.is_whitespace()).count();
        *chars.entry(l.size.round() as i32).or_default() += n;
    }
    chars
        .into_iter()
        .max_by_key(|&(size, n)| (n, size))
        .map(|(s, _)| s as f32)
        .filter(|s| *s > 0.0)
        .unwrap_or(12.0)
}

/// Lines out of the way: doubles, watermarks, microprint, page numbers and
/// running heads.
fn prepare(doc: &mut Doc, body: f32, strip: &[Regex]) {
    let band = |p: &Page, l: &Line| {
        let mid = l.top + l.height / 2.0;
        if mid < 0.09 * p.height {
            Some(true)
        } else if mid > 0.91 * p.height {
            Some(false)
        } else {
            None
        }
    };
    let digits = Regex::new(r"\d+").expect("digits regex");
    // what the margins repeat: (text without its digits, size, top or bottom)
    let mut seen: HashMap<(String, i32, bool), HashSet<usize>> = HashMap::new();
    for (n, p) in doc.pages.iter_mut().enumerate() {
        let mut keys: HashSet<(i64, i64, String)> = HashSet::new();
        p.lines.retain(|l| {
            let t = l.text();
            let double = !keys.insert((l.top as i64, l.left as i64, t.clone()));
            !double && l.size >= 0.55 * body && !strip.iter().any(|r| r.is_match(t.trim()))
        });
        for l in &p.lines {
            if let Some(top) = band(p, l) {
                let key = digits.replace_all(l.text().trim(), "#").to_string();
                seen.entry((key, l.size.round() as i32, top))
                    .or_default()
                    .insert(n);
            }
        }
    }
    let min_pages = 3;
    for p in &mut doc.pages {
        let snapshot: Vec<Option<bool>> = p.lines.iter().map(|l| band(p, l)).collect();
        let mut i = 0;
        p.lines.retain(|l| {
            let top = snapshot[i];
            i += 1;
            let Some(top) = top else { return true };
            let text = l.text();
            let t = text.trim();
            // a page number
            if t.chars().count() <= 4 && t.chars().all(|c| c.is_ascii_digit()) {
                return false;
            }
            let key = digits.replace_all(t, "#").to_string();
            let repeated = seen
                .get(&(key, l.size.round() as i32, top))
                .is_some_and(|s| s.len() >= min_pages);
            !repeated
        });
    }
}

// ----------------------------------------------------------------- layout

/// The lines of a page as blocks in reading order, each block a column or a
/// frame whose lines are in order and whose rows are merged.
fn layout_page(p: &Page, body: f32, styles: &[Style]) -> Vec<Vec<Line>> {
    let mut lines = p.lines.clone();
    glue_drop_caps(&mut lines, body);
    let cx = Cut { body };
    let mut blocks = Vec::new();
    cx.cut(lines, &mut blocks);
    blocks
        .into_iter()
        .map(|b| merge_rows(b, styles))
        .filter(|b| !b.is_empty())
        .collect()
}

/// A big initial on its own goes back on the first line it stands beside.
fn glue_drop_caps(lines: &mut Vec<Line>, body: f32) {
    let caps: Vec<usize> = (0..lines.len())
        .filter(|&i| {
            let t = lines[i].text();
            let t = t.trim();
            t.chars().count() == 1
                && t.starts_with(char::is_alphabetic)
                && lines[i].size >= 1.8 * body
        })
        .collect();
    let mut gone: Vec<usize> = Vec::new();
    for &c in &caps {
        let cap = lines[c].clone();
        let target = (0..lines.len())
            .filter(|&j| !caps.contains(&j) && lines[j].size < 1.5 * body)
            .filter(|&j| {
                let l = &lines[j];
                l.left >= cap.left + 0.4 * cap.width
                    && l.top >= cap.top - body
                    && l.top <= cap.bottom()
            })
            .min_by(|&a, &b| lines[a].top.total_cmp(&lines[b].top));
        if let Some(j) = target {
            let letter = cap.text().trim().to_string();
            let l = &mut lines[j];
            match l.spans.first_mut() {
                Some(s) => {
                    s.text = format!("{letter}{}", s.text.trim_start());
                }
                None => l.spans.push(Span {
                    text: letter,
                    bold: false,
                    italic: false,
                }),
            }
            gone.push(c);
        }
    }
    let mut i = 0;
    lines.retain(|_| {
        i += 1;
        !gone.contains(&(i - 1))
    });
}

struct Cut {
    body: f32,
}

impl Cut {
    /// XY-cut: split on a gutter between columns when there is one, else on
    /// the widest horizontal gap, until nothing splits.
    fn cut(&self, lines: Vec<Line>, out: &mut Vec<Vec<Line>>) {
        if lines.len() < 2 {
            if !lines.is_empty() {
                out.push(lines);
            }
            return;
        }
        if let Some(parts) = self.gutter(&lines) {
            for p in parts {
                self.cut(p, out);
            }
        } else if let Some((a, b)) = self.gap(&lines) {
            self.cut(a, out);
            self.cut(b, out);
        } else {
            out.push(lines);
        }
    }

    fn wide(&self, side: &[Line]) -> bool {
        side.iter().filter(|l| l.width >= 4.5 * self.body).count() >= 3
    }

    /// A gutter between two columns: the parts in reading order, the lines
    /// above the columns (a title across them), the left column, the right
    /// one, the lines below. A few lines may straddle the gutter, but only
    /// above or below the columns.
    fn gutter(&self, lines: &[Line]) -> Option<Vec<Vec<Line>>> {
        let min = (0.4 * self.body).max(5.0);
        let tolerance = (lines.len() / 20).min(4);
        // how many lines cover each stretch of the page
        let mut edges: Vec<f32> = lines.iter().flat_map(|l| [l.left, l.right()]).collect();
        edges.sort_by(f32::total_cmp);
        edges.dedup();
        let mut start: Option<f32> = None;
        for w in edges.windows(2) {
            let covering = lines
                .iter()
                .filter(|l| l.left < w[1] && l.right() > w[0])
                .count();
            if covering <= tolerance {
                start.get_or_insert(w[0]);
            } else if let Some(s) = start.take()
                && let Some(parts) = self.split_at_gutter(lines, s, w[0], min)
            {
                return Some(parts);
            }
        }
        None
    }

    fn split_at_gutter(
        &self,
        lines: &[Line],
        from: f32,
        to: f32,
        min: f32,
    ) -> Option<Vec<Vec<Line>>> {
        if to - from < min {
            return None;
        }
        let at = (from + to) / 2.0;
        let (mut left, mut right, mut span) = (Vec::new(), Vec::new(), Vec::new());
        for l in lines {
            if l.right() <= at {
                left.push(l.clone());
            } else if l.left >= at {
                right.push(l.clone());
            } else {
                span.push(l.clone());
            }
        }
        if !self.wide(&left) || !self.wide(&right) {
            return None;
        }
        let columns = left.iter().chain(&right);
        let top = columns.clone().map(|l| l.top).fold(f32::MAX, f32::min);
        let bottom = columns.map(|l| l.bottom()).fold(f32::MIN, f32::max);
        let slack = 0.5 * self.body;
        let (mut head, mut tail) = (Vec::new(), Vec::new());
        for l in span {
            if l.bottom() <= top + slack {
                head.push(l);
            } else if l.top >= bottom - slack {
                tail.push(l);
            } else {
                // a line across the middle of the columns: not a gutter
                return None;
            }
        }
        Some(
            [head, left, right, tail]
                .into_iter()
                .filter(|p| !p.is_empty())
                .collect(),
        )
    }

    fn gap(&self, lines: &[Line]) -> Option<(Vec<Line>, Vec<Line>)> {
        let min = self.body.max(12.0);
        let mut v: Vec<Line> = lines.to_vec();
        v.sort_by(|a, b| a.top.total_cmp(&b.top).then(a.left.total_cmp(&b.left)));
        let mut reach = v[0].bottom();
        let mut best: Option<(usize, f32)> = None;
        for (i, l) in v.iter().enumerate().skip(1) {
            let gap = l.top - reach;
            if gap >= min && best.is_none_or(|(_, g)| gap > g) {
                best = Some((i, gap));
            }
            reach = reach.max(l.bottom());
        }
        let (i, _) = best?;
        let b = v.split_off(i);
        Some((v, b))
    }
}

/// Lines of one block in reading order, those on the same row joined.
fn merge_rows(mut lines: Vec<Line>, styles: &[Style]) -> Vec<Line> {
    lines.sort_by(|a, b| a.top.total_cmp(&b.top).then(a.left.total_cmp(&b.left)));
    let mut rows: Vec<Vec<Line>> = Vec::new();
    for l in lines {
        let same_row = rows.last().is_some_and(|r| {
            let first = &r[0];
            let h = first.height.min(l.height).max(1.0);
            (l.top + l.height / 2.0 - (first.top + first.height / 2.0)).abs() < 0.45 * h
        });
        if same_row {
            if let Some(r) = rows.last_mut() {
                r.push(l);
            }
        } else {
            rows.push(vec![l]);
        }
    }
    rows.into_iter()
        .map(|mut r| {
            r.sort_by(|a, b| a.left.total_cmp(&b.left));
            let mut it = r.into_iter();
            let mut row = it.next().expect("a row has a line");
            let mut main_chars = row.text().trim().chars().count();
            for l in it {
                // cells of a table are apart; pieces of one line touch
                if l.left - (row.left + row.width) > 0.2 * l.size {
                    row.spans.push(Span {
                        text: " ".into(),
                        bold: false,
                        italic: false,
                    });
                }
                row.width = (l.right() - row.left).max(row.width);
                row.height = row.height.max(l.height);
                row.top = row.top.min(l.top);
                let n = l.text().trim().chars().count();
                if n > main_chars {
                    main_chars = n;
                    row.style = l.style;
                    row.size = l.size;
                }
                row.spans.extend(l.spans);
            }
            row.size = styles[row.style].size;
            row
        })
        .collect()
}

// --------------------------------------------------------------- headings

/// Which styles are titles, and at which Markdown level.
struct Heads {
    level: HashMap<usize, usize>,
    /// Level of a short bold line in body type.
    bold: usize,
}

/// Lines of the same style that follow one another: the length of the run
/// each line belongs to.
fn run_lengths(block: &[Line]) -> Vec<usize> {
    let mut out = vec![1; block.len()];
    let mut start = 0;
    for i in 1..=block.len() {
        let breaks = i == block.len() || {
            let (p, c) = (&block[i - 1], &block[i]);
            c.style != p.style || c.top - p.top > 1.8 * p.height.max(c.height)
        };
        if breaks {
            for o in &mut out[start..i] {
                *o = i - start;
            }
            start = i;
        }
    }
    out
}

fn heading_styles(laid: &[Vec<Vec<Line>>], styles: &[Style], body: f32) -> Heads {
    #[derive(Default, Clone)]
    struct Stat {
        lines: usize,
        short: usize,
        fields: usize,
        chars: usize,
    }
    let mut stat = vec![Stat::default(); styles.len()];
    for block in laid.iter().flatten() {
        let runs = run_lengths(block);
        for (l, run) in block.iter().zip(runs) {
            let t = l.text();
            let s = &mut stat[l.style];
            s.lines += 1;
            s.chars += t.trim().chars().count();
            if run <= 3 {
                s.short += 1;
            }
            if is_field(&t) {
                s.fields += 1;
            }
        }
    }
    let mut sizes: Vec<(usize, f32)> = Vec::new();
    for (i, s) in stat.iter().enumerate() {
        let size = styles[i].size;
        if s.lines > 0
            && size >= 1.12 * body
            && s.short * 10 >= s.lines * 6
            && s.fields * 4 < s.lines
            && s.chars <= 55 * s.lines
        {
            sizes.push((i, size));
        }
    }
    // One level per *major* size: the styles that carry the book's titles
    // (art-directed chapter openers, each in its own size, do not). A rare
    // style takes the level of the smallest major size at or above its own.
    let most = sizes.iter().map(|&(i, _)| stat[i].lines).max().unwrap_or(0);
    let major_min = (most / 10).max(3).min(most);
    let mut majors: Vec<f32> = Vec::new();
    let mut by_size: Vec<f32> = sizes
        .iter()
        .filter(|&&(i, _)| stat[i].lines >= major_min)
        .map(|&(_, s)| s)
        .collect();
    by_size.sort_by(|a, b| b.total_cmp(a));
    for s in by_size {
        if majors.last().is_none_or(|&l| l - s > 1.0) {
            majors.push(s);
        }
    }
    let level = sizes
        .iter()
        .map(|&(i, size)| {
            // majors are sorted largest first: the last one that reaches `size`
            let k = majors.iter().rposition(|&m| m + 1.0 >= size).unwrap_or(0);
            (i, 2 + k.min(3))
        })
        .collect::<HashMap<_, _>>();
    let deepest = level.values().copied().max().unwrap_or(2);
    Heads {
        bold: (deepest + 1).min(6),
        level,
    }
}

/// `Durée : instantanée`: a label and its value, a line of a stat block.
fn is_field(t: &str) -> bool {
    t.split_once(" : ").is_some_and(|(k, v)| {
        k.chars().count() <= 30 && !v.trim().is_empty() && !v.starts_with(char::is_uppercase)
    })
}

// ------------------------------------------------------------- paragraphs

#[derive(Debug, Clone, PartialEq)]
enum Kind {
    Para,
    Bullet,
    Head(usize),
}

#[derive(Debug, Clone)]
struct Para {
    kind: Kind,
    spans: Vec<Span>,
    style: usize,
    /// The last line of the paragraph does not end a sentence.
    open: bool,
}

fn render_page(blocks: Vec<Vec<Line>>, heads: &Heads, body: f32) -> String {
    let mut paras: Vec<Para> = Vec::new();
    for block in &blocks {
        let before = paras.len();
        block_paragraphs(block, heads, body, &mut paras);
        // a paragraph that goes on in the next column or frame
        if before > 0 && before < paras.len() {
            let (a, b) = paras.split_at_mut(before);
            let (prev, next) = (&mut a[before - 1], &b[0]);
            if prev.kind == Kind::Para
                && next.kind == Kind::Para
                && prev.open
                && prev.style == next.style
                && plain(&next.spans).starts_with(char::is_lowercase)
            {
                let next = paras.remove(before);
                let prev = &mut paras[before - 1];
                prev.open = next.open;
                append(&mut prev.spans, next.spans);
            }
        }
    }
    let mut out = String::new();
    let mut last: Option<Kind> = None;
    for p in &paras {
        let text = match &p.kind {
            Kind::Head(_) => plain(&p.spans),
            _ => render(&p.spans),
        };
        if text.is_empty() {
            continue;
        }
        let line = match &p.kind {
            Kind::Head(n) => format!("{} {}", "#".repeat(*n), text),
            Kind::Bullet => format!("- {text}"),
            Kind::Para => escape_markdown(&text),
        };
        if let Some(prev) = &last {
            let list = *prev == Kind::Bullet && p.kind == Kind::Bullet;
            out.push_str(if list { "\n" } else { "\n\n" });
        }
        out.push_str(&line);
        last = Some(p.kind.clone());
    }
    out
}

/// What a line is: a title of some level, or a body line.
fn line_kind(l: &Line, run: usize, heads: &Heads, body: f32, neighbours_bold: bool) -> Kind {
    if let Some(&n) = heads.level.get(&l.style)
        && run <= 3
    {
        return Kind::Head(n);
    }
    let t = l.text();
    let t = t.trim();
    if l.all_bold()
        && run == 1
        && !neighbours_bold
        && l.size >= 0.95 * body
        && t.chars().count() <= 70
        && t.chars().count() >= 3
        && !t.ends_with(|c: char| ENDERS.contains(&c) || c == ',')
    {
        return Kind::Head(heads.bold);
    }
    if starts_bullet(t) {
        Kind::Bullet
    } else {
        Kind::Para
    }
}

fn starts_bullet(t: &str) -> bool {
    t.starts_with(BULLETS) || t.starts_with("- ") || t.starts_with("– ") || t.starts_with("* ")
}

fn block_paragraphs(block: &[Line], heads: &Heads, body: f32, out: &mut Vec<Para>) {
    let runs = run_lengths(block);
    let widest = block.iter().map(|l| l.width).fold(0.0_f32, f32::max);
    let mut cur: Option<(Para, usize)> = None; // the paragraph and its last line
    for (i, l) in block.iter().enumerate() {
        let neighbours_bold =
            (i > 0 && block[i - 1].all_bold()) || block.get(i + 1).is_some_and(|n| n.all_bold());
        let kind = line_kind(l, runs[i], heads, body, neighbours_bold);
        let mut spans = l.spans.clone();
        if kind == Kind::Bullet {
            strip_bullet(&mut spans);
        }
        let text = plain(&spans);
        let continues = cur.as_ref().is_some_and(|(p, last)| {
            let prev = &block[*last];
            let same = match (&p.kind, &kind) {
                (Kind::Head(a), Kind::Head(b)) => a == b,
                (Kind::Para, Kind::Para) | (Kind::Bullet, Kind::Para) => true,
                _ => false,
            };
            let same_style = prev.style == l.style;
            let gap = l.top - prev.top;
            // (a bullet's text hangs, so its first line says nothing)
            let indented = p.kind == Kind::Para && l.left - prev.left > 0.5 * l.size.max(body);
            // a bullet's text hangs: a line back at the bullet starts afresh
            let hangs = p.kind != Kind::Bullet || l.left >= block[*last].left - 1.0;
            let ended = p.kind == Kind::Para && prev.width < 0.7 * widest && !p.open;
            same && (same_style || p.kind == Kind::Bullet)
                && gap <= 1.55 * prev.height.max(l.height)
                && !indented
                && hangs
                && !ended
        });
        if continues {
            if let Some((p, last)) = cur.as_mut() {
                append(&mut p.spans, spans);
                p.open = is_open(&text, &p.kind);
                *last = i;
            }
        } else {
            if let Some((p, _)) = cur.take() {
                out.push(p);
            }
            cur = Some((
                Para {
                    open: is_open(&text, &kind),
                    kind,
                    spans,
                    style: l.style,
                },
                i,
            ));
        }
    }
    if let Some((p, _)) = cur {
        out.push(p);
    }
}

fn is_open(text: &str, kind: &Kind) -> bool {
    matches!(kind, Kind::Para | Kind::Bullet)
        && !text.trim_end().ends_with(|c: char| ENDERS.contains(&c))
}

fn strip_bullet(spans: &mut [Span]) {
    if let Some(s) = spans.iter_mut().find(|s| !s.text.trim().is_empty()) {
        let t = s.text.trim_start();
        let rest = t
            .strip_prefix(BULLETS)
            .or_else(|| t.strip_prefix("- "))
            .or_else(|| t.strip_prefix("– "))
            .or_else(|| t.strip_prefix("* "))
            .unwrap_or(t);
        s.text = rest.trim_start().to_string();
    }
}

fn plain(spans: &[Span]) -> String {
    spans
        .iter()
        .map(|s| s.text.as_str())
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Add the next line to a paragraph: a word hyphenated at the line end is
/// mended, else a space goes between.
fn append(spans: &mut Vec<Span>, mut next: Vec<Span>) {
    if let Some(s) = next.iter_mut().find(|s| !s.text.trim().is_empty()) {
        s.text = s.text.trim_start().to_string();
    }
    let Some(last) = spans.iter_mut().rev().find(|s| !s.text.trim().is_empty()) else {
        spans.extend(next);
        return;
    };
    last.text = last.text.trim_end().to_string();
    let first = next
        .iter()
        .find(|s| !s.text.trim().is_empty())
        .map(|s| s.text.clone())
        .unwrap_or_default();
    let mut chars = last.text.chars().rev();
    let hyphenated = chars.next() == Some('-')
        && chars.next().is_some_and(char::is_alphabetic)
        && first.starts_with(char::is_lowercase);
    if hyphenated {
        let word: String = first.chars().take_while(|c| c.is_alphabetic()).collect();
        if !KEEP_HYPHEN_BEFORE.contains(&word.as_str()) {
            last.text.pop();
        }
    } else {
        last.text.push(' ');
    }
    spans.extend(next);
}

/// Spans as Markdown: runs of one style under one pair of markers, the
/// markers kept off the spaces.
fn render(spans: &[Span]) -> String {
    let mut runs: Vec<(String, bool, bool)> = Vec::new();
    for s in spans {
        // a bare space takes the style around it
        let (b, i) = if s.text.trim().is_empty() {
            runs.last().map_or((false, false), |r| (r.1, r.2))
        } else {
            (s.bold, s.italic)
        };
        match runs.last_mut() {
            Some(r) if r.1 == b && r.2 == i => r.0.push_str(&s.text),
            _ => runs.push((s.text.clone(), b, i)),
        }
    }
    let mut out = String::new();
    for (text, bold, italic) in runs {
        let core = text.trim();
        if core.is_empty() {
            out.push(' ');
            continue;
        }
        let marker = match (bold, italic) {
            (true, true) => "***",
            (true, false) => "**",
            (false, true) => "*",
            (false, false) => "",
        };
        if text.starts_with(char::is_whitespace) {
            out.push(' ');
        }
        // `a*, b*` does not open an emphasis: leading punctuation stays out
        let split = core
            .find(|c: char| c.is_alphanumeric() || "«([“\"'*".contains(c))
            .unwrap_or(core.len());
        let (lead, core) = if marker.is_empty() {
            ("", core)
        } else {
            core.split_at(split)
        };
        if core.is_empty() {
            out.push_str(lead);
            if text.ends_with(char::is_whitespace) {
                out.push(' ');
            }
            continue;
        }
        out.push_str(lead);
        out.push_str(marker);
        out.push_str(&core.replace('*', "\\*"));
        out.push_str(marker);
        if text.ends_with(char::is_whitespace) {
            out.push(' ');
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A page of `pdftohtml -xml` from `(top, left, width, font, text)`.
    fn page(n: usize, lines: &[(i32, i32, i32, usize, &str)]) -> String {
        let mut s = format!(
            "<page number=\"{n}\" position=\"absolute\" top=\"0\" left=\"0\" height=\"1000\" width=\"800\">\n"
        );
        for (top, left, width, font, text) in lines {
            s.push_str(&format!(
                "<text top=\"{top}\" left=\"{left}\" width=\"{width}\" height=\"18\" font=\"{font}\">{text}</text>\n"
            ));
        }
        s.push_str("</page>\n");
        s
    }

    const FONTS: &str = "<fontspec id=\"0\" size=\"16\" family=\"AB+Body\" color=\"#000000\"/>\n\
        <fontspec id=\"1\" size=\"30\" family=\"AB+Title\" color=\"#000000\"/>\n\
        <fontspec id=\"2\" size=\"22\" family=\"AB+Title\" color=\"#000000\"/>\n\
        <fontspec id=\"3\" size=\"50\" family=\"AB+Title\" color=\"#000000\"/>\n\
        <fontspec id=\"4\" size=\"17\" family=\"AB+Wingdings\" color=\"#000000\"/>\n";

    fn run(pages: &[String]) -> Vec<String> {
        let xml = format!("<pdf2xml>\n{FONTS}{}</pdf2xml>", pages.concat());
        convert(&xml, &[]).into_iter().map(|(_, t)| t).collect()
    }

    /// Lines of one column, 20 px apart.
    fn column(top: i32, left: i32, texts: &[&str]) -> Vec<(i32, i32, i32, usize, String)> {
        texts
            .iter()
            .enumerate()
            .map(|(i, t)| (top + 20 * i as i32, left, 300, 0, t.to_string()))
            .collect()
    }

    fn refs(v: &[(i32, i32, i32, usize, String)]) -> Vec<(i32, i32, i32, usize, &str)> {
        v.iter()
            .map(|(a, b, c, d, e)| (*a, *b, *c, *d, e.as_str()))
            .collect()
    }

    #[test]
    fn paragraphs_by_indent_and_hyphens() {
        let mut v = column(
            100,
            100,
            &[
                "Les Nephilim sont des êtres immatériels faits des",
                "champs magiques qui animent la Terre, d’ori-",
                "chalque et d’argent.",
                "Le second paragraphe commence après une retraite",
                "et finit ici.",
            ],
        );
        v[3].1 = 118;
        v[4].1 = 100;
        let t = &run(&[page(1, &refs(&v))])[0];
        assert_eq!(
            t,
            "Les Nephilim sont des êtres immatériels faits des champs magiques qui animent la \
             Terre, d’orichalque et d’argent.\n\n\
             Le second paragraphe commence après une retraite et finit ici."
        );
    }

    #[test]
    fn two_columns_read_one_after_the_other() {
        let mut v = column(
            100,
            60,
            &[
                "Premier paragraphe de la colonne",
                "de gauche qui se poursuit sur",
                "plusieurs lignes assez longues.",
            ],
        );
        v.extend(column(
            100,
            440,
            &[
                "Colonne de droite qui commence",
                "en haut de la page et qui est",
                "aussi assez longue pour compter.",
            ],
        ));
        // the XML order is not the reading order
        v.sort_by_key(|l| l.0);
        let t = &run(&[page(1, &refs(&v))])[0];
        assert_eq!(
            t,
            "Premier paragraphe de la colonne de gauche qui se poursuit sur plusieurs lignes \
             assez longues.\n\n\
             Colonne de droite qui commence en haut de la page et qui est aussi assez longue \
             pour compter."
        );
    }

    #[test]
    fn a_paragraph_goes_on_in_the_next_column() {
        let mut v = column(
            100,
            60,
            &[
                "Le texte de la colonne de gauche",
                "garde sa première phrase entière.",
                "Puis il se coupe au milieu d’une phrase et",
            ],
        );
        v.extend(column(
            100,
            440,
            &[
                "continue tout en haut de la colonne",
                "de droite, puis la page se termine",
                "sans autre forme de procès.",
            ],
        ));
        v.sort_by_key(|l| l.0);
        let t = &run(&[page(1, &refs(&v))])[0];
        assert!(
            t.contains("au milieu d’une phrase et continue tout en haut"),
            "{t}"
        );
        assert!(!t.contains("\n\n"), "{t}");
    }

    #[test]
    fn titles_by_size_and_stat_lines_are_not() {
        let mut v = vec![
            (100, 100, 400, 3, "Chapitre"),
            (200, 100, 400, 1, "Le Ka"),
            (
                260,
                100,
                300,
                0,
                "Un paragraphe de texte courant qui est assez",
            ),
            (
                280,
                100,
                300,
                0,
                "long pour compter comme du corps de texte.",
            ),
            (330, 100, 300, 2, "La vision-Ka"),
            (
                390,
                100,
                300,
                0,
                "Encore du texte de corps pour la suite du",
            ),
            (410, 100, 300, 0, "propos, sur deux lignes."),
        ];
        v.sort_by_key(|l| l.0);
        let t = &run(&[page(1, &v)])[0];
        assert_eq!(
            t,
            "## Chapitre\n\n### Le Ka\n\n\
             Un paragraphe de texte courant qui est assez long pour compter comme du corps de texte.\n\n\
             #### La vision-Ka\n\n\
             Encore du texte de corps pour la suite du propos, sur deux lignes."
        );
    }

    #[test]
    fn page_numbers_and_running_heads_go() {
        let pages: Vec<String> = (1..=5)
            .map(|n| {
                let num = n.to_string();
                let body = format!("Du texte de la page {n} qui est un peu long.");
                page(
                    n,
                    &[
                        (20, 100, 200, 0, "Le Grimoire des Nephilim"),
                        (200, 100, 300, 0, body.as_str()),
                        (960, 400, 20, 0, num.as_str()),
                    ],
                )
            })
            .collect();
        let t = run(&pages);
        assert_eq!(t[2], "Du texte de la page 3 qui est un peu long.");
    }

    #[test]
    fn drop_caps_bullets_and_emphasis() {
        let v = [
            (100, 60, 40, 3, "D"),
            (104, 110, 300, 0, "ans Nephilim, vous jouez un être"),
            (124, 110, 300, 0, "<b>très</b> ancien et <i>fort</i>."),
            (170, 60, 20, 4, "l"),
            (170, 90, 300, 0, "Premier point"),
            (190, 90, 300, 0, "qui se poursuit"),
            (210, 60, 20, 4, "l"),
            (210, 90, 300, 0, "Second point"),
        ];
        let t = &run(&[page(1, &v)])[0];
        assert_eq!(
            t,
            "Dans Nephilim, vous jouez un être **très** ancien et *fort*.\n\n\
             - Premier point qui se poursuit\n- Second point"
        );
    }

    #[test]
    fn scanned_pages_are_empty() {
        let t = run(&[page(1, &[])]);
        assert_eq!(t, [""]);
    }

    #[test]
    fn entities_and_ligatures() {
        assert_eq!(
            decode("A &amp; B &#233;t&#xe9; ﬁn&nbsp;:"),
            "A & B été fin :"
        );
    }

    #[test]
    fn emphasis_never_opens_on_punctuation() {
        let span = |text: &str, italic: bool| Span {
            text: text.into(),
            bold: false,
            italic,
        };
        let s = [span("Guy Debord", false), span(", La Société", true)];
        assert_eq!(render(&s), "Guy Debord, *La Société*");
        let s = [span("« Le spectacle. »", true)];
        assert_eq!(render(&s), "*« Le spectacle. »*");
    }

    #[test]
    fn a_title_across_two_columns_is_above_them() {
        let mut v = vec![(20, 250, 300, 1, "Tiphereth".to_string())];
        v.extend(column(
            60,
            60,
            &[
                "Premier paragraphe de la colonne",
                "de gauche qui se poursuit sur",
                "plusieurs lignes assez longues.",
            ],
        ));
        v.extend(column(
            60,
            400,
            &[
                "Colonne de droite qui commence",
                "en haut de la page et qui est",
                "aussi assez longue pour compter.",
            ],
        ));
        v.sort_by_key(|l| l.0);
        let t = &run(&[page(1, &refs(&v))])[0];
        assert!(t.starts_with("## Tiphereth\n\nPremier paragraphe"), "{t}");
        assert!(t.contains("longues.\n\nColonne de droite"), "{t}");
    }
}
