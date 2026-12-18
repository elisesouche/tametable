//! Text cleanup applied to every extracted unit. Pure functions.

use regex::Regex;

/// Words that follow a line-end hyphen and keep it: `c’est-` / `à-dire`,
/// `peut-` / `être`, inversions like `dit-` / `il`.
pub(crate) const KEEP_HYPHEN_BEFORE: &[&str] = &[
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

/// Characters that end a sentence (or a line that introduces a list).
pub(crate) const ENDERS: &[char] = &['.', '!', '?', ':', '»', '…', ';'];
/// Bullet glyphs PDFs use; a bullet starts a list item of its own.
pub(crate) const BULLETS: &[char] = &['•', '◦', '▪', '●', '■', '·', '‣', '○'];

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Para,
    Bullet,
}

/// Turn the hard-wrapped lines of a PDF page into Markdown paragraphs, so
/// the text reads (and searches) as prose. Lines are joined with spaces,
/// except where a paragraph ends:
/// - a line ends a sentence and falls short of the block's width,
/// - a title: all capitals, or short and unpunctuated with a capital
///   starting the next line,
/// - before a bullet (`- `) or a numbered item.
///
/// A block that goes on in lower case after a blank line (a wrapped line
/// the PDF put in a block of its own, a drop cap) is joined to the one
/// before. Paragraphs that would read as Markdown syntax (`# `, `> `, `|`,
/// a rule) are escaped.
///
/// Meant for text out of `pdftotext` or OCR, not for Markdown sources.
pub fn reflow(text: &str) -> String {
    let numbered = Regex::new(r"^\d{1,2}[.)]\s+\S").expect("numbered regex");
    let mut blocks: Vec<String> = Vec::new();
    for block in text.split("\n\n") {
        let lines: Vec<&str> = block
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect();
        if lines.is_empty() {
            continue;
        }
        let longest = lines.iter().map(|l| l.chars().count()).max().unwrap_or(0);
        let mut paras: Vec<(Kind, String)> = Vec::new();
        // Whether the next line may continue the last paragraph.
        let mut open = false;
        for (i, line) in lines.iter().enumerate() {
            let next = lines.get(i + 1).copied();
            let bullet = line
                .strip_prefix(BULLETS)
                .or_else(|| line.strip_prefix("- "))
                .or_else(|| line.strip_prefix("* "))
                .or_else(|| line.strip_prefix("+ "))
                .or_else(|| line.strip_prefix("– "))
                .map(str::trim_start)
                .filter(|r| !r.is_empty());
            let item = numbered.is_match(line);
            let body = bullet.unwrap_or(line);
            match paras.last_mut() {
                Some((_, p)) if open && bullet.is_none() && !item => {
                    p.push(' ');
                    p.push_str(line);
                }
                _ => paras.push((
                    if bullet.is_some() {
                        Kind::Bullet
                    } else {
                        Kind::Para
                    },
                    body.to_string(),
                )),
            }
            open = !ends_paragraph(line, next, longest);
        }
        let mut out = String::new();
        for (i, (kind, p)) in paras.iter().enumerate() {
            if i > 0 {
                let both = *kind == Kind::Bullet && paras[i - 1].0 == Kind::Bullet;
                out.push_str(if both { "\n" } else { "\n\n" });
            }
            match kind {
                Kind::Bullet => {
                    out.push_str("- ");
                    out.push_str(p);
                }
                Kind::Para => out.push_str(&escape_markdown(p)),
            }
        }
        blocks.push(out);
    }
    join_continuations(blocks).join("\n\n")
}

/// The paragraph is over after `line` (`next` is the line below it, if any).
fn ends_paragraph(line: &str, next: Option<&str>, longest: usize) -> bool {
    let len = line.chars().count() as f64;
    // a sentence ends short of the margin (a wrapped line runs to it)
    if line.ends_with(ENDERS) && len < 0.85 * longest as f64 {
        return true;
    }
    let Some(next) = next else { return true };
    // a drop cap on its own line starts the paragraph under a title
    if next.chars().count() == 1 && next.starts_with(char::is_uppercase) {
        return true;
    }
    let (caps, next_caps) = (is_caps(line), is_caps(next));
    // a capitalized title, or the text coming back after one
    if caps != next_caps {
        return true;
    }
    // a short, unpunctuated line followed by a capital: a title or a label
    len <= 60.0
        && len < 0.6 * longest as f64
        && !line.ends_with(|c: char| ENDERS.contains(&c) || matches!(c, ',' | '(' | '-'))
        && next.starts_with(|c: char| c.is_uppercase() || c == '«')
}

/// At least three letters, none of them lower case.
fn is_caps(line: &str) -> bool {
    let mut letters = line.chars().filter(|c| c.is_alphabetic()).peekable();
    letters.peek().is_some()
        && line.chars().count() <= 80
        && line.chars().filter(|c| c.is_alphabetic()).count() >= 3
        && letters.all(|c| !c.is_lowercase())
}

/// Blocks the PDF split in the middle of a sentence go back together: a
/// block that starts in lower case continues the one before it, unless that
/// one is over (a sentence or a title). A drop cap comes out as a block of
/// its own (`D`, then `ans Nephilim…`): the letter goes back on its word.
fn join_continuations(blocks: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::with_capacity(blocks.len());
    for b in blocks {
        let Some(prev) = out.last() else {
            out.push(b);
            continue;
        };
        let lowercase = b.starts_with(char::is_lowercase);
        let last_line = prev.rsplit('\n').next().unwrap_or("");
        let cap = {
            let mut cs = prev.rsplit("\n\n").next().unwrap_or("").chars();
            matches!((cs.next(), cs.next()), (Some(c), None) if c.is_uppercase())
        };
        let open = !last_line.ends_with(ENDERS) && !is_caps(last_line);
        if lowercase && (cap || open) {
            let prev = out.pop().unwrap_or_default();
            out.push(if cap {
                format!("{prev}{b}")
            } else {
                format!("{prev} {b}")
            });
        } else {
            out.push(b);
        }
    }
    out
}

/// A paragraph that Markdown would take for syntax gets a backslash.
pub(crate) fn escape_markdown(p: &str) -> String {
    let rule = p.len() >= 3 && p.chars().all(|c| matches!(c, '-' | '=' | '_' | '*' | ' '));
    if rule || p.starts_with(['#', '>', '|']) {
        format!("\\{p}")
    } else {
        p.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reflow_joins_wrapped_lines() {
        let t = "Les Nephilim sont des êtres de magie pure, des créatures\nélémentaires qui s’incarnent dans des corps humains appelés\nSimulacres.\nIls cherchent l’Agartha depuis des siècles, et leur quête les\nmène à travers les âges.";
        assert_eq!(
            reflow(t),
            "Les Nephilim sont des êtres de magie pure, des créatures élémentaires qui s’incarnent dans des corps humains appelés Simulacres.\n\nIls cherchent l’Agartha depuis des siècles, et leur quête les mène à travers les âges."
        );
    }

    #[test]
    fn reflow_keeps_bullets_and_headings() {
        let t = "LE FEU\nL’élément du Feu est celui de la passion, de la colère et de la\ncréation, il brûle tout ce qu’il touche.\n• Brûlure : le Feu blesse\n• Éclat : le Feu éblouit";
        let r = reflow(t);
        assert!(r.starts_with("LE FEU\n\nL’élément du Feu"), "{r}");
        assert!(
            r.contains("touche.\n\n- Brûlure : le Feu blesse\n- Éclat : le Feu éblouit"),
            "{r}"
        );
    }

    #[test]
    fn reflow_escapes_markdown_syntax() {
        assert_eq!(reflow("# pas un titre"), "\\# pas un titre");
        assert_eq!(reflow("> citation"), "\\> citation");
        assert_eq!(reflow("----"), "\\----");
        assert_eq!(reflow("Un.\n\n\nDeux."), "Un.\n\nDeux.");
    }

    #[test]
    fn reflow_keeps_a_title_apart_from_a_drop_cap() {
        let t = "En quelques mots\nD\n\nans Nephilim Légende, vous jouez un être.";
        assert_eq!(
            reflow(t),
            "En quelques mots\n\nDans Nephilim Légende, vous jouez un être."
        );
    }

    #[test]
    fn reflow_keeps_a_title_apart_from_a_quote() {
        let t = "Les actions\n« Au commencement était l’action. »";
        assert_eq!(
            reflow(t),
            "Les actions\n\n« Au commencement était l’action. »"
        );
    }

    #[test]
    fn reflow_puts_drop_caps_back() {
        let t = "D\n\nans Nephilim Légende, vous jouez un être.\n\nA\n\nUne autre.";
        assert_eq!(
            reflow(t),
            "Dans Nephilim Légende, vous jouez un être.\n\nA\n\nUne autre."
        );
    }

    #[test]
    fn reflow_keeps_a_paragraph_that_wraps_around_a_float() {
        let t = "Lorsque les PJ sont confrontés à une situation\ndont l’issue est incertaine et revêt une certaine importance dramatique, ils doivent entreprendre des\nactions pour résoudre la situation. Le MJ s’emploie\nà décrire la situation.";
        assert_eq!(reflow(t).matches("\n").count(), 0, "{}", reflow(t));
    }

    #[test]
    fn reflow_splits_titles_from_the_text_after_them() {
        let t = "Les actions\ndes Nephilim\nL’approche\nEn règle générale, un Nephilim qui utilise un\nVécu peut choisir de quelle manière";
        assert_eq!(
            reflow(t),
            "Les actions des Nephilim\n\nL’approche\n\nEn règle générale, un Nephilim qui utilise un Vécu peut choisir de quelle manière"
        );
    }

    #[test]
    fn reflow_joins_blocks_that_continue_in_lower_case() {
        let t = "Il peut choisir\n\nd’utiliser ce PS immédiatement pour soigner un\n\ndegré de la chute.\n\nNote : autre chose.";
        assert_eq!(
            reflow(t),
            "Il peut choisir d’utiliser ce PS immédiatement pour soigner un degré de la chute.\n\nNote : autre chose."
        );
    }

    #[test]
    fn reflow_narrow_columns_still_join() {
        // A sidebar: every line is short, none ends a sentence.
        let t = "Le Chariot guide\nles Nephilim dans\nleur quête de\nl’Agartha.";
        assert_eq!(
            reflow(t),
            "Le Chariot guide les Nephilim dans leur quête de l’Agartha."
        );
    }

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
