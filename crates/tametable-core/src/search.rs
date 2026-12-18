//! Full-text search over the records of a vault: every word of the query must
//! appear (case and accents ignored) in the title, aliases, tags or body.
//! Files are read on each query, like `unlinked_mentions`: fine at this scale.

use serde::Serialize;

use crate::markdown::split_frontmatter;
use crate::vault::Vault;

#[derive(Debug, Clone, Serialize)]
pub struct SearchHit {
    pub id: String,
    pub score: u32,
    /// A line of the body around the best match (empty if only the title matched).
    pub snippet: String,
    /// UTF-16 ranges in `snippet`, as JavaScript sees them.
    pub highlights: Vec<(usize, usize)>,
    /// 0-based line of the file the snippet comes from (none if only the
    /// title matched), for the editor to open the record there.
    pub line: Option<usize>,
}

const SNIPPET_CHARS: usize = 160;

/// One char to one char, so indexes into folded text are indexes into the original.
fn fold_char(c: char) -> char {
    let lower = c.to_lowercase().next().unwrap_or(c);
    match deunicode::deunicode_char(lower) {
        Some(s) if s.chars().count() == 1 => s.chars().next().unwrap().to_ascii_lowercase(),
        _ => lower,
    }
}

fn fold(s: &str) -> Vec<char> {
    s.chars().map(fold_char).collect()
}

fn find_all(hay: &[char], needle: &[char]) -> Vec<usize> {
    if needle.is_empty() || needle.len() > hay.len() {
        return vec![];
    }
    (0..=hay.len() - needle.len())
        .filter(|&i| hay[i..i + needle.len()] == *needle)
        .collect()
}

impl Vault {
    /// Records matching `query`, best first. Title matches outrank aliases,
    /// aliases outrank tags, tags outrank the body.
    pub fn search(&self, query: &str, limit: usize) -> Vec<SearchHit> {
        let terms: Vec<Vec<char>> = query.split_whitespace().map(fold).collect();
        if terms.is_empty() {
            return vec![];
        }
        let whole = fold(
            &terms
                .iter()
                .map(|t| t.iter().collect::<String>())
                .collect::<Vec<_>>()
                .join(" "),
        );
        let mut hits = vec![];
        for r in self.records.values() {
            let title = fold(&r.title);
            let aliases: Vec<Vec<char>> = r.aliases.iter().map(|a| fold(a)).collect();
            let tags: Vec<Vec<char>> = r.tags.iter().map(|t| fold(t)).collect();
            let id = fold(&r.id);
            let text = self.read(&r.id).unwrap_or_default();
            let body_start = split_frontmatter(&text).map_or(0, |(_, _, b)| b);
            let body = &text[body_start..];
            // Lines of the body, folded once.
            let lines: Vec<(&str, Vec<char>)> = body.lines().map(|l| (l, fold(l))).collect();
            let body_line = text[..body_start].matches('\n').count();

            let mut score = 0u32;
            let mut ok = true;
            for t in &terms {
                let mut s = 0;
                if !find_all(&title, t).is_empty() {
                    s += 10;
                }
                if aliases.iter().any(|a| !find_all(a, t).is_empty()) {
                    s += 6;
                }
                if tags.iter().any(|a| !find_all(a, t).is_empty()) {
                    s += 4;
                }
                if !find_all(&id, t).is_empty() {
                    s += 2;
                }
                let n: usize = lines.iter().map(|(_, l)| find_all(l, t).len()).sum();
                s += n.min(5) as u32;
                if s == 0 {
                    ok = false;
                    break;
                }
                score += s;
            }
            if !ok {
                continue;
            }
            if title == whole {
                score += 20;
            } else if title.starts_with(&whole) {
                score += 8;
            }
            let (snippet, highlights, at) = snippet(&lines, &terms);
            hits.push(SearchHit {
                id: r.id.clone(),
                score,
                snippet,
                highlights,
                line: at.map(|i| body_line + i),
            });
        }
        hits.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.id.cmp(&b.id)));
        hits.truncate(limit);
        hits
    }
}

/// The first body line holding the most distinct terms, cut around the first
/// match, with the highlighted ranges and the index of that line.
fn snippet(
    lines: &[(&str, Vec<char>)],
    terms: &[Vec<char>],
) -> (String, Vec<(usize, usize)>, Option<usize>) {
    let best = lines
        .iter()
        .enumerate()
        .map(|(i, (raw, f))| {
            let n = terms.iter().filter(|t| !find_all(f, t).is_empty()).count();
            (n, i, raw, f)
        })
        .filter(|(n, ..)| *n > 0)
        .max_by_key(|(n, i, ..)| (*n, std::cmp::Reverse(*i)));
    let Some((_, at, raw, folded)) = best else {
        // Title-only match: show the first line of text, unhighlighted.
        let first = lines
            .iter()
            .map(|l| l.0.trim())
            .find(|l| !l.is_empty() && *l != "---");
        let s: String = first.unwrap_or("").chars().take(SNIPPET_CHARS).collect();
        return (s, vec![], None);
    };
    let chars: Vec<char> = raw.chars().collect();
    let first = terms
        .iter()
        .filter_map(|t| find_all(folded, t).first().copied())
        .min()
        .unwrap_or(0);
    let start = first.saturating_sub(40);
    let end = (start + SNIPPET_CHARS).min(chars.len());
    let window: String = chars[start..end].iter().collect();
    let (lead, window_f) = (window.trim_start(), &folded[start..end]);
    let skipped = window.chars().count() - lead.chars().count();
    let mut text = String::new();
    if start > 0 {
        text.push('…');
    }
    let offset = text.encode_utf16().count();
    text.push_str(lead);
    let wf = &window_f[skipped..];
    let mut ranges: Vec<(usize, usize)> = vec![];
    for t in terms {
        for i in find_all(wf, t) {
            let a = offset + lead.chars().take(i).map(char::len_utf16).sum::<usize>();
            let b = a + lead
                .chars()
                .skip(i)
                .take(t.len())
                .map(char::len_utf16)
                .sum::<usize>();
            ranges.push((a, b));
        }
    }
    ranges.sort();
    (text, ranges, Some(at))
}
