//! The quality gate: flag units whose extracted text is missing or
//! garbled, so the LLM repair stage transcribes them from the image.
//! Deterministic and cheap; it only decides what is worth an LLM call.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Flag {
    /// (Almost) no text: a scan, or a full-page illustration.
    Empty,
    /// Many tokens that are not words (OCR noise, broken encoding).
    Garbled,
    /// Many one- and two-letter fragments (letter-spaced or broken words).
    Fragmented,
    /// Little or no text on a page of a book that otherwise has text: an
    /// illustration or a chapter title, most likely. Not worth an LLM call
    /// unless asked for (see [`reclassify`]).
    Sparse,
}

impl Flag {
    /// Whether the repair stage takes the unit by default.
    pub fn needs_repair(self) -> bool {
        self != Flag::Sparse
    }
}

/// Above this share of empty units, a book is a scan: its empty units are
/// pages to transcribe. Below it, they are art or title pages (`Sparse`).
pub const SCANNED_RATIO: f64 = 0.5;

/// Book-level pass over the per-unit verdicts: in a book that is mostly
/// text, `Empty` units become `Sparse`.
pub fn reclassify(units: &mut [crate::units::Unit]) {
    if units.is_empty() {
        return;
    }
    let empty = units
        .iter()
        .filter(|u| matches!(u.flag, Some(Flag::Empty | Flag::Sparse)))
        .count();
    let scanned = empty as f64 / units.len() as f64 >= SCANNED_RATIO;
    for u in units {
        if matches!(u.flag, Some(Flag::Empty | Flag::Sparse)) {
            u.flag = Some(if scanned { Flag::Empty } else { Flag::Sparse });
        }
    }
}

/// Fewer non-space characters than this: `Empty`.
pub const MIN_CHARS: usize = 120;
const MAX_GARBAGE: f64 = 0.15;
const MAX_FRAGMENTS: f64 = 0.30;
/// Below this many tokens the ratios mean little.
const MIN_TOKENS: usize = 20;

/// French (and English) words of one or two letters: not fragments.
const SHORT_WORDS: &[&str] = &[
    "a", "à", "y", "o", "l", "d", "j", "n", "s", "c", "m", "t", "qu", "au", "ce", "ci", "de", "du",
    "en", "es", "et", "eu", "il", "je", "la", "le", "les", "lui", "ma", "me", "mi", "ne", "ni",
    "nu", "on", "ou", "où", "pu", "sa", "se", "si", "ta", "te", "tu", "un", "va", "vu", "an", "as",
    "at", "be", "by", "do", "go", "he", "if", "in", "is", "it", "no", "of", "or", "so", "to", "up",
    "we", "x", "i", "v", "ii", "iv", "vi", "ix", "xi", "pj", "mj", "pc", "dd",
];

pub fn assess(text: &str) -> Option<Flag> {
    let chars = text.chars().filter(|c| !c.is_whitespace()).count();
    if chars < MIN_CHARS {
        return Some(Flag::Empty);
    }
    let tokens: Vec<&str> = text.split_whitespace().collect();
    if tokens.len() < MIN_TOKENS {
        return None;
    }
    let mut garbage = 0usize;
    let mut fragments = 0usize;
    for t in &tokens {
        if is_garbage(t) {
            garbage += 1;
            continue;
        }
        let word = t.trim_matches(|c: char| !c.is_alphanumeric());
        let letters = word.chars().count();
        if (1..=2).contains(&letters)
            && word.chars().all(|c| c.is_alphabetic())
            && !SHORT_WORDS.contains(&word.to_lowercase().as_str())
        {
            fragments += 1;
        }
    }
    let n = tokens.len() as f64;
    if garbage as f64 / n > MAX_GARBAGE {
        return Some(Flag::Garbled);
    }
    if fragments as f64 / n > MAX_FRAGMENTS {
        return Some(Flag::Fragmented);
    }
    None
}

/// A token that no clean extraction produces: replacement or private-use
/// characters, control characters, or letters tangled with odd symbols.
fn is_garbage(t: &str) -> bool {
    if t.chars().any(|c| {
        c == '\u{FFFD}' || ('\u{E000}'..='\u{F8FF}').contains(&c) || (c.is_control() && c != '\t')
    }) {
        return true;
    }
    let letters = t.chars().filter(|c| c.is_alphabetic()).count();
    let odd = t
        .chars()
        .filter(|c| matches!(c, '~' | '^' | '|' | '{' | '}' | '<' | '>' | '`' | '\\'))
        .count();
    (letters > 0 && odd > 0 && !t.contains("://")) || (letters == 0 && odd > 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = "Les Nephilim sont des êtres de magie pure, des créatures \
        élémentaires qui s’incarnent dans des corps humains appelés Simulacres. \
        Ils cherchent l’Agartha depuis des siècles, et leur quête les mène à \
        travers les âges, de l’Atlantide à nos jours, au milieu des sociétés \
        secrètes qui les traquent sans relâche.";

    #[test]
    fn good_text_passes() {
        assert_eq!(assess(GOOD), None);
    }

    #[test]
    fn empty_and_tiny() {
        assert_eq!(assess(""), Some(Flag::Empty));
        assert_eq!(assess("Intensité 2\n\n12"), Some(Flag::Empty));
    }

    #[test]
    fn garbled() {
        let t = "L~s N^ph|lim s{nt d<s êtr>s d\u{FFFD} m@gie p~re, d\u{FFFD}s cr|atures \
            él^mentaires qu| s’inc~rnent d<ns d\u{FFFD}s c{rps hum~ins app|lés Sim^lacres. \
            Ils cherchent l’Agartha depuis des siècles et leur quête les mène loin.";
        assert_eq!(assess(t), Some(Flag::Garbled));
    }

    #[test]
    fn empty_pages_are_scans_only_in_a_scanned_book() {
        use crate::units::{Method, Unit};
        let unit = |text: &str| Unit {
            loc: "1".into(),
            flag: assess(text),
            text: text.into(),
            method: Method::Extracted,
        };
        let mut textual = vec![unit(GOOD), unit(GOOD), unit("")];
        reclassify(&mut textual);
        assert_eq!(textual[2].flag, Some(Flag::Sparse));
        assert!(!Flag::Sparse.needs_repair());
        let mut scanned = vec![unit(""), unit(""), unit(GOOD)];
        reclassify(&mut scanned);
        assert_eq!(scanned[0].flag, Some(Flag::Empty));
        assert!(Flag::Empty.needs_repair());
    }

    #[test]
    fn fragmented() {
        let t = "L e s N e p h i l i m s o n t d e s ê t r e s d e m a g i e p u r e \
            d e s c r é a t u r e s é l é m e n t a i r e s q u i s’ i n c a r n e n t \
            d a n s d e s c o r p s h u m a i n s a p p e l é s S i m u l a c r e s";
        assert_eq!(assess(&t.repeat(2)), Some(Flag::Fragmented));
    }
}
