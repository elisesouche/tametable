//! Adapters: turn a source into units (`{loc, text}`), whatever its format.
//! A locator is a page number for paged sources, else a section anchor.
//!
//! Pages the text layer got wrong (a scan, a broken encoding) go through OCR
//! right here, during extraction: no LLM is involved anywhere.

use crate::assess::{Flag, assess, reclassify};
use crate::clean::{clean, reflow};
use crate::layout;
use crate::manifest::{Book, Format, Manifest, ext};
use crate::toc::{self, TocEntry};
use anyhow::{Context, bail};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// Where a unit's text comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Method {
    /// The adapter (pdftotext, the text file, the command).
    Extracted,
    /// Recognized from the page image (the text layer was missing or bad).
    Ocr,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Unit {
    pub loc: String,
    pub text: String,
    pub method: Method,
    /// The quality gate's verdict on the text as it stands: `None` is good,
    /// `Sparse` is art or a title page, anything else is still unreadable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flag: Option<Flag>,
}

/// What extracting a book gives.
#[derive(Debug, Clone, Default)]
pub struct Extraction {
    pub units: Vec<Unit>,
    /// The table of contents the source itself carries (PDF bookmarks, or
    /// the headings of a text source); empty when there is none.
    pub outline: Vec<TocEntry>,
    /// Things worth telling the user (OCR missing, outline unreadable).
    pub notes: Vec<String>,
}

/// An OCR program: argv, `{image}` replaced by the page image; it prints
/// the recognized text on stdout.
#[derive(Debug, Clone, PartialEq)]
pub struct Ocr {
    pub argv: Vec<String>,
}

impl Ocr {
    pub fn tesseract() -> Self {
        Ocr {
            argv: ["tesseract", "{image}", "-", "-l", "fra+eng"]
                .map(String::from)
                .to_vec(),
        }
    }

    /// Tesseract, when it is on the PATH.
    pub fn detect() -> Option<Self> {
        let path = std::env::var_os("PATH")?;
        std::env::split_paths(&path)
            .any(|d| d.join("tesseract").is_file())
            .then(Self::tesseract)
    }

    fn run(&self, image: &Path) -> anyhow::Result<String> {
        let argv: Vec<String> = self
            .argv
            .iter()
            .map(|a| a.replace("{image}", &image.to_string_lossy()))
            .collect();
        let (prog, args) = argv.split_first().context("empty OCR command")?;
        let out = Command::new(prog)
            .args(args)
            // a few pages at a time, one thread each
            .env("OMP_THREAD_LIMIT", "1")
            .output()
            .with_context(|| format!("running {prog}"))?;
        if !out.status.success() {
            bail!(
                "{prog} failed: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            );
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }
}

/// Bumped whenever extraction or cleaning changes, to invalidate caches.
pub const EXTRACT_VERSION: u32 = 5;

/// A key that changes whenever the source, the cleaning rules or the OCR
/// that could apply to it change.
pub fn source_key(m: &Manifest, b: &Book, ocr: Option<&Ocr>) -> anyhow::Result<String> {
    let src = m.source(b);
    let format = b.format(m.root());
    let mut parts = vec![
        format!("v{EXTRACT_VERSION}"),
        format!("{format:?}"),
        m.strip_hash(),
        b.command.join("\u{1f}"),
    ];
    if matches!(format, Format::Pdf | Format::Images) {
        parts.push(match ocr {
            Some(o) => format!("ocr:{}", o.argv.join("\u{1f}")),
            None => "ocr:none".into(),
        });
    }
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

/// Extract and clean the units of a book, then OCR the pages whose text is
/// still missing or bad (when `ocr` is given).
pub fn extract(m: &Manifest, b: &Book, ocr: Option<&Ocr>) -> anyhow::Result<Extraction> {
    extract_with(m, b, ocr, &|_, _, _| true)
}

/// What an extraction reports as it goes: a step ("reading text", "OCR",
/// "outline") and how far along it is (`done` of `total`, 0 of 0 when
/// unknown). It answers whether to go on: `false` stops the OCR.
pub type Observer<'a> = &'a (dyn Fn(&'static str, usize, usize) -> bool + Sync);

/// [`extract`], reporting its steps.
pub fn extract_with(
    m: &Manifest,
    b: &Book,
    ocr: Option<&Ocr>,
    on: Observer,
) -> anyhow::Result<Extraction> {
    let strip = m.strip_regexes()?;
    on("reading text", 0, 0);
    let src = m.source(b);
    let format = b.format(m.root());
    let mut notes = Vec::new();
    // the text already comes as Markdown (paragraphs, titles): no reflow
    let mut laid_out = false;
    let raw: Vec<(String, String)> = match format {
        Format::Pdf => match layout::extract(&src, &strip) {
            Ok(p) => {
                laid_out = true;
                p
            }
            Err(e) => {
                notes.push(format!(
                    "{}: page layout unavailable, plain text used ({e:#})",
                    b.id
                ));
                pages(&pdftotext(&src)?)
            }
        },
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
    // Hard-wrapped lines become paragraphs, for what comes out of a page
    // layout; Markdown and command output are already structured.
    let wrapped = matches!(format, Format::Pdf | Format::Images);
    let mut units: Vec<Unit> = raw
        .into_iter()
        .map(|(loc, text)| finish(loc, &text, &strip, wrapped && !laid_out))
        .collect();
    reclassify(&mut units);

    if units
        .iter()
        .any(|u| u.flag.is_some_and(|f| f.needs_repair()))
    {
        match ocr {
            Some(o) if wrapped => ocr_flagged(m, b, &mut units, &strip, o, &mut notes, on),
            Some(_) => {}
            None if wrapped => notes.push(format!(
                "{}: some pages have no usable text; install tesseract to read them",
                b.id
            )),
            None => {}
        }
    }

    on("outline", 0, 0);
    let locs: Vec<String> = units.iter().map(|u| u.loc.clone()).collect();
    let outline = match format {
        Format::Pdf => match toc::pdf_outline(&src) {
            Ok(t) => toc::keep_known(t, &locs),
            Err(e) => {
                notes.push(format!("{}: no outline ({e:#})", b.id));
                vec![]
            }
        },
        Format::Text | Format::Command
            if units.iter().any(|u| u.text.trim_start().starts_with('#')) =>
        {
            toc::heading_toc(&units)
        }
        _ => vec![],
    };
    Ok(Extraction {
        units,
        outline,
        notes,
    })
}

fn finish(loc: String, text: &str, strip: &[Regex], wrapped: bool) -> Unit {
    let text = clean(text, strip);
    let flag = assess(&text);
    Unit {
        flag,
        loc,
        text: if wrapped { reflow(&text) } else { text },
        method: Method::Extracted,
    }
}

/// OCR the units the quality gate flagged, a few at a time. A page is
/// replaced when the recognized text is good, or at least longer.
fn ocr_flagged(
    m: &Manifest,
    b: &Book,
    units: &mut [Unit],
    strip: &[Regex],
    ocr: &Ocr,
    notes: &mut Vec<String>,
    on: Observer,
) {
    let todo: Vec<usize> = units
        .iter()
        .enumerate()
        .filter(|(_, u)| u.flag.is_some_and(|f| f.needs_repair()))
        .map(|(i, _)| i)
        .collect();
    let dir = match tempfile::tempdir() {
        Ok(d) => d,
        Err(e) => return notes.push(format!("{}: OCR: {e}", b.id)),
    };
    let jobs = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(2)
        .clamp(1, 4)
        .min(todo.len());
    let next = AtomicUsize::new(0);
    let finished = AtomicUsize::new(0);
    let failed = AtomicBool::new(false);
    let results: Vec<std::sync::Mutex<Option<anyhow::Result<String>>>> =
        todo.iter().map(|_| std::sync::Mutex::new(None)).collect();
    on("OCR", 0, todo.len());
    std::thread::scope(|s| {
        for _ in 0..jobs {
            s.spawn(|| {
                loop {
                    let k = next.fetch_add(1, Ordering::SeqCst);
                    if k >= todo.len() || failed.load(Ordering::SeqCst) {
                        break;
                    }
                    let loc = &units[todo[k]].loc;
                    let r = recognize(m, b, loc, dir.path(), ocr);
                    if r.is_err() {
                        failed.store(true, Ordering::SeqCst);
                    }
                    *results[k].lock().unwrap() = Some(r);
                    let n = finished.fetch_add(1, Ordering::SeqCst) + 1;
                    if !on("OCR", n, todo.len()) {
                        failed.store(true, Ordering::SeqCst);
                    }
                }
            });
        }
    });
    let (mut done, mut stopped) = (0, false);
    for (k, cell) in results.into_iter().enumerate() {
        match cell.into_inner().unwrap() {
            Some(Ok(text)) => {
                if apply_ocr(&mut units[todo[k]], &text, strip) {
                    done += 1;
                }
            }
            // the first error is the cause; the rest are its echoes
            Some(Err(e)) if !stopped => {
                stopped = true;
                notes.push(format!("{}: OCR stopped: {e:#}", b.id));
            }
            Some(Err(_)) | None => {}
        }
    }
    notes.push(format!(
        "{}: OCR read {done} of {} page(s)",
        b.id,
        todo.len()
    ));
}

fn recognize(m: &Manifest, b: &Book, loc: &str, tmp: &Path, ocr: &Ocr) -> anyhow::Result<String> {
    let image = render(m, b, loc, tmp, 300)?.context("this source has no page images")?;
    let text = ocr.run(&image);
    // a rendered page is scratch; a scan is the user's file
    if image.starts_with(tmp) {
        let _ = std::fs::remove_file(&image);
    }
    text
}

/// Take the OCR text for `u` when it is better than what the text layer
/// gave. Whatever OCR could not make readable stays flagged, except pages
/// with little text, which are art or titles: nothing more to do for them.
fn apply_ocr(u: &mut Unit, text: &str, strip: &[Regex]) -> bool {
    let cleaned = clean(text, strip);
    let flag = assess(&cleaned);
    if flag == Some(Flag::Empty) {
        // nothing to read: an illustration or a title page
        if u.flag == Some(Flag::Empty) {
            u.flag = Some(Flag::Sparse);
        }
        return false;
    }
    let size = |t: &str| t.chars().filter(|c| !c.is_whitespace()).count();
    if flag.is_some() && size(&cleaned) <= size(&u.text) {
        return false;
    }
    u.text = reflow(&cleaned);
    u.method = Method::Ocr;
    u.flag = flag;
    true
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

/// An image of the unit for OCR: a PNG rendered from the PDF page at `dpi`
/// into `out_dir`, or the scan itself. None for text sources.
pub fn render(
    m: &Manifest,
    b: &Book,
    loc: &str,
    out_dir: &Path,
    dpi: u32,
) -> anyhow::Result<Option<PathBuf>> {
    let src = m.source(b);
    match b.format(m.root()) {
        Format::Pdf => {
            let page: u32 = loc.parse().context("PDF locators are page numbers")?;
            std::fs::create_dir_all(out_dir)?;
            let prefix = out_dir.join(format!("{}-p{page:04}", b.id));
            let status = Command::new("pdftoppm")
                .args(["-r", &dpi.to_string(), "-png", "-singlefile"])
                .args(["-f", &page.to_string(), "-l", &page.to_string()])
                .arg(&src)
                .arg(&prefix)
                .stderr(std::process::Stdio::null())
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
        let u = extract(&m, &m.books[0], None).unwrap().units;
        assert_eq!(u.len(), 2);
        assert_eq!(u[0].loc, "1");
        assert!(u[0].text.starts_with("hello from /"));
        assert_eq!(u[0].flag, Some(Flag::Empty));
        assert_eq!(u[1].loc, "b");
    }

    const GOOD: &str = "Les Nephilim sont des êtres de magie pure, des créatures \
        élémentaires qui s’incarnent dans des corps humains appelés Simulacres. \
        Ils cherchent l’Agartha depuis des siècles, et leur quête les mène à \
        travers les âges, de l’Atlantide à nos jours.";

    /// A folder of three "scans" and a fake OCR that answers by file name.
    fn scan_library(ocr_text: &str) -> (tempfile::TempDir, Manifest, Ocr) {
        let dir = tempfile::tempdir().unwrap();
        let scans = dir.path().join("scans");
        std::fs::create_dir(&scans).unwrap();
        for n in ["a.png", "b.png", "c.png"] {
            std::fs::write(scans.join(n), n).unwrap();
        }
        std::fs::write(
            dir.path().join("library.toml"),
            "[[book]]\nid = \"scan\"\ntitle = \"Scan\"\npath = \"scans\"\n",
        )
        .unwrap();
        let script = dir.path().join("ocr.sh");
        // page b is a blank illustration; the others read fine
        std::fs::write(
            &script,
            format!("#!/bin/sh\ncase \"$1\" in *b.png) echo '12';; *) echo '{ocr_text}';; esac\n"),
        )
        .unwrap();
        let m = Manifest::load(&dir.path().join("library.toml")).unwrap();
        let ocr = Ocr {
            argv: vec!["sh".into(), script.display().to_string(), "{image}".into()],
        };
        (dir, m, ocr)
    }

    #[test]
    fn scans_are_read_by_ocr() {
        let (_dir, m, ocr) = scan_library(GOOD);
        let x = extract(&m, &m.books[0], Some(&ocr)).unwrap();
        assert_eq!(x.units.len(), 3);
        assert_eq!(x.units[0].method, Method::Ocr);
        assert_eq!(x.units[0].flag, None);
        assert!(x.units[0].text.starts_with("Les Nephilim sont"));
        // OCR found nothing on the illustration: it is sparse, not broken.
        assert_eq!(x.units[1].flag, Some(Flag::Sparse));
        assert!(
            x.notes.iter().any(|n| n.contains("OCR read 2 of 3")),
            "{:?}",
            x.notes
        );
    }

    #[test]
    fn scans_stay_flagged_without_ocr_and_the_key_notices() {
        let (_dir, m, ocr) = scan_library(GOOD);
        let x = extract(&m, &m.books[0], None).unwrap();
        assert!(x.units.iter().all(|u| u.flag == Some(Flag::Empty)));
        assert!(x.notes.iter().any(|n| n.contains("tesseract")));
        let b = &m.books[0];
        assert_ne!(
            source_key(&m, b, None).unwrap(),
            source_key(&m, b, Some(&ocr)).unwrap()
        );
    }

    #[test]
    fn a_failing_ocr_is_reported_once_and_keeps_the_flags() {
        let (_dir, m, _) = scan_library(GOOD);
        let ocr = Ocr {
            argv: vec!["false".into()],
        };
        let x = extract(&m, &m.books[0], Some(&ocr)).unwrap();
        assert!(x.units.iter().all(|u| u.method == Method::Extracted));
        assert_eq!(
            x.notes.iter().filter(|n| n.contains("OCR stopped")).count(),
            1
        );
    }
}
