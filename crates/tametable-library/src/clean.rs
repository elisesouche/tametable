//! Text cleanup applied to every extracted unit. Pure functions.

use regex::Regex;

/// Words that follow a line-end hyphen and keep it: `c’est-` / `à-dire`,
/// `peut-` / `être`, inversions like `dit-` / `il`.
const KEEP_HYPHEN_BEFORE: &[&str] = &[
    "à", "être", "il", "ils", "elle", "elles", "on", "t", "ce", "je", "tu", "nous", "vous", "là",
    "ci", "même", "mêmes", "y",
];

/// Clean one unit of extracted text:
/// - drop lines matching any `strip` regex (watermarks, running heads),
/// - remove soft hyphens (U+00AD),
/// - join words hyphenated across a line break (`intéres-` + `sant`),
/// - trim trailing spaces and collapse runs of blank lines.
pub fn clean(text: &str, strip: &[Regex]) -> String {
    let text = text.replace('\u{00AD}', "");
    let lines: Vec<&str> = text
        .lines()
        .map(|l| l.trim_end())
        .filter(|l| !strip.iter().any(|r| r.is_match(l)))
        .collect();

    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    let mut blank_run = 0;
    while i < lines.len() {
        let mut line = lines[i].to_string();
        i += 1;
        // A hyphenated word at the end of the line: the next line moves up
        // (again, if the joined line ends with a hyphen too).
        while let Some(next) = lines.get(i)
            && let Some(joined) = join_hyphen(&line, next)
        {
            line = joined;
            i += 1;
        }
        if line.trim().is_empty() {
            blank_run += 1;
            if blank_run > 1 {
                continue;
            }
        } else {
            blank_run = 0;
        }
        out.push_str(&line);
        out.push('\n');
    }
    out.trim().to_string()
}

/// `line` ends with `letter-` and `next` starts with a lowercase letter:
/// the whole joined line (without the hyphen, unless the next word is one
/// that keeps it), else None.
fn join_hyphen(line: &str, next: &str) -> Option<String> {
    let head = line.strip_suffix('-')?;
    let before = head.chars().last()?;
    if !before.is_alphabetic() {
        return None;
    }
    let next = next.trim_start();
    let first = next.chars().next()?;
    if !first.is_lowercase() {
        return None;
    }
    let word: String = next
        .chars()
        .take_while(|c| c.is_alphabetic())
        .collect::<String>();
    let keep = KEEP_HYPHEN_BEFORE.contains(&word.as_str());
    Some(if keep {
        format!("{line}{next}")
    } else {
        format!("{head}{next}")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_watermark_and_soft_hyphens() {
        let re = vec![Regex::new(r"^- \S+@\S+ - \d{8}/").unwrap()];
        let t = "- someone@example.com - 20240806/866/1/2\n\nLes \u{00AD}Nephilim\n";
        assert_eq!(clean(t, &re), "Les Nephilim");
    }

    #[test]
    fn joins_hyphenated_words() {
        assert_eq!(
            clean("un texte intéres-\nsant ici", &[]),
            "un texte intéressant ici"
        );
        assert_eq!(clean("c’est-\nà-dire", &[]), "c’est-à-dire");
        assert_eq!(clean("peut-\nêtre", &[]), "peut-être");
        // A dash before a capital or a list item is not a hyphenation.
        assert_eq!(clean("Feu-\nTerre", &[]), "Feu-\nTerre");
        assert_eq!(clean("a -\nb", &[]), "a -\nb");
        // Chains: a joined line that ends with a hyphen again.
        assert_eq!(clean("ab-\ncd-\nef", &[]), "abcdef");
    }

    #[test]
    fn collapses_blank_lines() {
        assert_eq!(clean("a\n\n\n\nb\n", &[]), "a\n\nb");
    }
}
