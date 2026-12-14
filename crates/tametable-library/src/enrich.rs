//! `library enrich`: the LLM stages, run through `claude -p` (headless, the
//! user's own login). Never automatic, resumable, and every output is a
//! reviewable file in `<manifest dir>/library/<book>/` that a later run won't
//! overwrite once the GM has edited it.
//!
//! - **repair**: a flagged page (scan, broken text layer) is rendered to an
//!   image, which Claude reads and transcribes → `repaired/p0042.md`.
//! - **toc**: the PDF outline when there is one (no LLM), the headings of a
//!   text source, else Claude reads the first lines of every page →
//!   `sections.json`.
//! - **sections**: one call per section (long ones split, at most
//!   [`SECTION_PAGES`] pages): a summary and the named entities →
//!   `sections/NNN-slug.md` (+ `.entities.json`), merged into
//!   `entities.json`.
//!
//! Prompts are French; `<manifest dir>/library/prompts/{repair,toc,section}.md`
//! override them (`{book}`, `{page}`, `{file}`, `{title}`, `{range}`, `{text}`).

use crate::data::{BookData, Entity, Section, TocEntry, section_file};
use crate::manifest::{Book, Format, Manifest};
use crate::units::{self, Method, Unit};
use crate::{Library, fold};
use anyhow::{Context, bail};
use serde_json::{Value, json};
use std::collections::{BTreeMap, VecDeque};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tametable_core::settings::Llm;

/// Longest section sent in one call, in pages.
pub const SECTION_PAGES: usize = 15;
/// A call that takes longer is killed (and retried by the next run).
const CALL_TIMEOUT: Duration = Duration::from_secs(600);

#[derive(Debug, Clone, Default)]
pub struct Options {
    /// Book ids; empty means every book.
    pub books: Vec<String>,
    /// The stages; none set means all three.
    pub repair: bool,
    pub toc: bool,
    pub sections: bool,
    /// Repair exactly these units (flagged or not); one book only.
    pub pages: Vec<String>,
    /// Redo what was already generated (hand-edited files stay untouched).
    pub force: bool,
    /// Count the calls, call nothing, write nothing.
    pub dry_run: bool,
    /// Stop starting calls once the reported cost passes this.
    pub budget_usd: Option<f64>,
    /// Set it to stop: running calls finish, no new one starts.
    pub cancel: Arc<AtomicBool>,
}

#[derive(Debug, Default, serde::Serialize)]
pub struct Report {
    /// Calls planned (dry run) or started.
    pub calls: usize,
    pub done: usize,
    pub failed: usize,
    /// Outputs not written because the GM edited the file.
    pub kept: usize,
    /// Files written without the LLM (outlines, text headings, merges).
    pub written: usize,
    /// Characters of input sent (or to send): about 4 per token.
    pub input_chars: usize,
    pub cost_usd: f64,
    pub stopped_by_budget: bool,
    pub cancelled: bool,
}

type Log<'a> = &'a mut (dyn FnMut(&str) + Send);

type Prepare = Box<dyn FnOnce(&Path) -> anyhow::Result<()> + Send>;
type Apply = Box<dyn FnOnce(&Value) -> anyhow::Result<bool> + Send>;

/// One `claude -p` call.
struct Call {
    label: String,
    model: String,
    prompt: String,
    schema: Value,
    /// An image to put in the call's folder, as `file`, for Claude to Read.
    image: Option<Prepare>,
    /// Write the result; false when a hand-edited file was kept.
    apply: Apply,
}

impl Library {
    pub fn enrich(&self, llm: &Llm, o: &Options, log: Log) -> anyhow::Result<Report> {
        let books: Vec<Book> = if o.books.is_empty() {
            self.manifest.books.clone()
        } else {
            o.books
                .iter()
                .map(|id| self.book(id).cloned())
                .collect::<anyhow::Result<_>>()?
        };
        if !o.pages.is_empty() && books.len() != 1 {
            bail!("--pages needs exactly one book");
        }
        let all = !(o.repair || o.toc || o.sections);
        let mut report = Report::default();

        if all || o.repair {
            let mut calls = Vec::new();
            for b in &books {
                calls.extend(self.repair_calls(llm, b, o, log)?);
            }
            self.run(llm, calls, o, &mut report, "repair", log);
        }
        // Planned TOCs, for the dry run's section counts.
        let mut tocs: BTreeMap<String, Vec<TocEntry>> = BTreeMap::new();
        if all || o.toc {
            let mut calls = Vec::new();
            for b in &books {
                if let Some(c) = self.toc_stage(llm, b, o, &mut report, &mut tocs, log)? {
                    calls.push(c);
                }
            }
            self.run(llm, calls, o, &mut report, "toc", log);
        }
        if all || o.sections {
            let mut calls = Vec::new();
            for b in &books {
                calls.extend(self.section_calls(llm, b, o, &tocs, log)?);
            }
            self.run(llm, calls, o, &mut report, "sections", log);
            if !o.dry_run && !o.cancel.load(Ordering::SeqCst) {
                for b in &books {
                    match merge_entities(&self.book_data(&b.id)) {
                        Ok(true) => report.written += 1,
                        Ok(false) => {}
                        Err(e) => log(&format!("{}: entities: {e:#}", b.id)),
                    }
                }
            }
        }
        report.cancelled = o.cancel.load(Ordering::SeqCst);
        Ok(report)
    }

    fn repair_calls(
        &self,
        llm: &Llm,
        b: &Book,
        o: &Options,
        log: Log,
    ) -> anyhow::Result<Vec<Call>> {
        let format = b.format(self.manifest.root());
        if matches!(format, Format::Text | Format::Command) {
            return Ok(vec![]);
        }
        let units = match self.units(&b.id) {
            Ok(u) => u,
            Err(e) => {
                log(&format!("{}: {e:#} (run `library index` first)", b.id));
                return Ok(vec![]);
            }
        };
        let data = self.book_data(&b.id);
        let wanted: Vec<&Unit> = units
            .iter()
            .filter(|u| {
                if !o.pages.is_empty() {
                    o.pages.contains(&u.loc)
                } else {
                    // redo the LLM's repairs when forced, never the GM's
                    u.flag.is_some_and(|f| f.needs_repair())
                        && (u.method == Method::Extracted || (o.force && u.method == Method::Llm))
                }
            })
            .filter(|u| o.force || !data.exists(&BookData::repaired_rel(&u.loc)))
            .collect();
        let template = prompt_template(&self.manifest, "repair", REPAIR);
        let mut calls = Vec::new();
        for u in wanted {
            let ext = match format {
                Format::Images => units::render(&self.manifest, b, &u.loc, Path::new(""))?
                    .and_then(|p| p.extension().map(|e| e.to_string_lossy().to_lowercase()))
                    .unwrap_or_else(|| "png".into()),
                _ => "png".into(),
            };
            let file = format!("page.{ext}");
            let prompt = fill(
                &template,
                &[
                    ("book", &b.title),
                    ("page", &units::loc_label(b, &u.loc)),
                    ("file", &file),
                ],
                "",
            );
            let (m, book, loc) = (self.manifest.clone(), b.clone(), u.loc.clone());
            let (d, loc2) = (data.clone(), u.loc.clone());
            calls.push(Call {
                label: format!("{} {}", b.id, units::loc_label(b, &u.loc)),
                model: llm.repair_model.clone(),
                prompt,
                schema: json!({
                    "type": "object",
                    "properties": { "text": { "type": "string" } },
                    "required": ["text"],
                }),
                image: Some(Box::new(move |dir: &Path| {
                    let img =
                        units::render(&m, &book, &loc, dir)?.context("this source has no image")?;
                    std::fs::copy(&img, dir.join(&file))?;
                    Ok(())
                })),
                apply: Box::new(move |out: &Value| {
                    let text = out["text"].as_str().unwrap_or_default().trim();
                    d.write_generated(&BookData::repaired_rel(&loc2), &format!("{text}\n"))
                }),
            });
        }
        Ok(calls)
    }

    /// Writes the outline or the text headings itself; returns the LLM call
    /// when the book has neither.
    fn toc_stage(
        &self,
        llm: &Llm,
        b: &Book,
        o: &Options,
        report: &mut Report,
        tocs: &mut BTreeMap<String, Vec<TocEntry>>,
        log: Log,
    ) -> anyhow::Result<Option<Call>> {
        let data = self.book_data(&b.id);
        if !o.force && data.exists("sections.json") {
            return Ok(None);
        }
        let units = match self.units(&b.id) {
            Ok(u) => u,
            Err(e) => {
                log(&format!("{}: {e:#} (run `library index` first)", b.id));
                return Ok(None);
            }
        };
        let direct = match b.format(self.manifest.root()) {
            Format::Pdf => pdf_outline(&self.manifest.source(b))?,
            Format::Text | Format::Command if !b.paged(self.manifest.root()) => heading_toc(&units),
            _ => vec![],
        };
        if !direct.is_empty() {
            let toc = keep_known(direct, &units);
            log(&format!(
                "{}: toc from the {} ({} entries)",
                b.id,
                if b.paged(self.manifest.root()) {
                    "outline"
                } else {
                    "headings"
                },
                toc.len()
            ));
            if !o.dry_run
                && data.write_generated("sections.json", &serde_json::to_string_pretty(&toc)?)?
            {
                report.written += 1;
            }
            tocs.insert(b.id.clone(), toc);
            return Ok(None);
        }
        let lines: Vec<String> = units
            .iter()
            .filter(|u| !u.text.trim().is_empty())
            .map(|u| {
                let head: String = u.text.split_whitespace().collect::<Vec<_>>().join(" ");
                format!("[{}] {}", u.loc, head.chars().take(300).collect::<String>())
            })
            .collect();
        if lines.is_empty() {
            log(&format!("{}: no text for a toc (repair it first)", b.id));
            return Ok(None);
        }
        let prompt = fill(
            &prompt_template(&self.manifest, "toc", TOC),
            &[("book", &b.title)],
            &lines.join("\n"),
        );
        let locs: Vec<String> = units.iter().map(|u| u.loc.clone()).collect();
        Ok(Some(Call {
            label: format!("{} toc", b.id),
            model: llm.enrich_model.clone(),
            prompt,
            schema: json!({
                "type": "object",
                "properties": { "entries": { "type": "array", "items": {
                    "type": "object",
                    "properties": {
                        "title": { "type": "string" },
                        "level": { "type": "integer", "minimum": 1, "maximum": 3 },
                        "start": { "type": "string" },
                    },
                    "required": ["title", "level", "start"],
                }}},
                "required": ["entries"],
            }),
            image: None,
            apply: Box::new(move |out: &Value| {
                let toc: Vec<TocEntry> = serde_json::from_value(out["entries"].clone())?;
                let toc = keep_known_locs(toc, &locs);
                if toc.is_empty() {
                    bail!("no usable entry");
                }
                data.write_generated("sections.json", &serde_json::to_string_pretty(&toc)?)
            }),
        }))
    }

    fn section_calls(
        &self,
        llm: &Llm,
        b: &Book,
        o: &Options,
        tocs: &BTreeMap<String, Vec<TocEntry>>,
        log: Log,
    ) -> anyhow::Result<Vec<Call>> {
        let data = self.book_data(&b.id);
        let toc = match tocs.get(&b.id) {
            Some(t) => t.clone(),
            None => data.toc(),
        };
        if toc.is_empty() {
            log(&format!(
                "{}: no toc yet, sections after the toc stage",
                b.id
            ));
            return Ok(vec![]);
        }
        let units = self.units(&b.id)?;
        let locs: Vec<String> = units.iter().map(|u| u.loc.clone()).collect();
        let template = prompt_template(&self.manifest, "section", SECTION);
        let mut calls = Vec::new();
        for (n, p) in plan_sections(&toc, &locs, SECTION_PAGES)
            .into_iter()
            .enumerate()
        {
            let stem = format!("sections/{:03}-{}", n + 1, short_slug(&p.title));
            let file = format!("{stem}.md");
            if !o.force && data.exists(&file) {
                continue;
            }
            let pages = &units[p.first..=p.last];
            let text = pages
                .iter()
                .map(|u| format!("[{}]\n{}", u.loc, u.text.trim()))
                .collect::<Vec<_>>()
                .join("\n\n");
            let range = format!(
                "{} à {}",
                units::loc_label(b, &pages[0].loc),
                units::loc_label(b, &pages[pages.len() - 1].loc)
            );
            let prompt = fill(
                &template,
                &[("book", &b.title), ("title", &p.title), ("range", &range)],
                &text,
            );
            let section = Section {
                title: p.title.clone(),
                level: p.level,
                start: pages[0].loc.clone(),
                end: pages[pages.len() - 1].loc.clone(),
                entities: vec![],
                summary: String::new(),
                file: String::new(),
            };
            let section_locs: Vec<String> = pages.iter().map(|u| u.loc.clone()).collect();
            let d = data.clone();
            calls.push(Call {
                label: format!("{} {} ({range})", b.id, p.title),
                model: llm.enrich_model.clone(),
                prompt,
                schema: json!({
                    "type": "object",
                    "properties": {
                        "summary": { "type": "string" },
                        "entities": { "type": "array", "items": {
                            "type": "object",
                            "properties": {
                                "name": { "type": "string" },
                                "type": { "type": "string" },
                                "aliases": { "type": "array", "items": { "type": "string" } },
                                "note": { "type": "string" },
                                "locs": { "type": "array", "items": { "type": "string" } },
                            },
                            "required": ["name", "type", "note", "locs"],
                        }},
                    },
                    "required": ["summary", "entities"],
                }),
                image: None,
                apply: Box::new(move |out: &Value| {
                    let mut entities: Vec<Entity> =
                        serde_json::from_value(out["entities"].clone())?;
                    for e in &mut entities {
                        e.locs.retain(|l| section_locs.contains(l));
                        if e.locs.is_empty() {
                            e.locs.push(section_locs[0].clone());
                        }
                    }
                    let mut s = section;
                    s.entities = entities.iter().map(|e| e.name.clone()).collect();
                    s.summary = out["summary"]
                        .as_str()
                        .unwrap_or_default()
                        .trim()
                        .to_string();
                    let a = d.write_generated(&file, &section_file(&s))?;
                    let b = d.write_generated(
                        &format!("{stem}.entities.json"),
                        &serde_json::to_string_pretty(&entities)?,
                    )?;
                    Ok(a && b)
                }),
            });
        }
        Ok(calls)
    }

    /// Run the calls on a pool of `llm.jobs` workers; in a dry run, count them.
    fn run(
        &self,
        llm: &Llm,
        calls: Vec<Call>,
        o: &Options,
        report: &mut Report,
        stage: &str,
        log: Log,
    ) {
        if calls.is_empty() {
            return;
        }
        let chars: usize = calls.iter().map(|c| c.prompt.chars().count()).sum();
        report.calls += calls.len();
        report.input_chars += chars;
        if o.dry_run {
            log(&format!(
                "{stage}: {} call(s), ~{}k tokens of text in (model {})",
                calls.len(),
                chars / 4000,
                calls[0].model
            ));
            for c in &calls {
                log(&format!("  {}", c.label));
            }
            return;
        }
        if report.stopped_by_budget || o.cancel.load(Ordering::SeqCst) {
            return;
        }
        let n = calls.len();
        log(&format!("{stage}: {n} call(s)"));
        let queue = Mutex::new(calls.into_iter().collect::<VecDeque<_>>());
        let started = AtomicUsize::new(0);
        let stop = AtomicBool::new(false);
        let shared = Mutex::new((&mut *report, &mut *log));
        let apply_lock = Mutex::new(());
        let scratch = std::env::temp_dir().join(format!("tametable-enrich-{}", std::process::id()));
        std::thread::scope(|s| {
            for _ in 0..llm.jobs.max(1) {
                s.spawn(|| {
                    while !stop.load(Ordering::SeqCst) && !o.cancel.load(Ordering::SeqCst) {
                        let Some(call) = queue.lock().unwrap().pop_front() else {
                            break;
                        };
                        let i = started.fetch_add(1, Ordering::SeqCst) + 1;
                        let dir = scratch.join(i.to_string());
                        let label = call.label.clone();
                        let result = run_call(&llm.command, call, &dir, &apply_lock);
                        let _ = std::fs::remove_dir_all(&dir);
                        let mut g = shared.lock().unwrap();
                        let (r, log) = &mut *g;
                        let msg = match result {
                            Ok((cost, written)) => {
                                r.cost_usd += cost;
                                if written {
                                    r.done += 1;
                                    "ok".to_string()
                                } else {
                                    r.kept += 1;
                                    "kept the hand-edited file".to_string()
                                }
                            }
                            Err(e) => {
                                r.failed += 1;
                                format!("error: {e:#}")
                            }
                        };
                        log(&format!("[{i}/{n}] {label}: {msg}"));
                        if o.budget_usd.is_some_and(|b| r.cost_usd >= b) && !r.stopped_by_budget {
                            r.stopped_by_budget = true;
                            stop.store(true, Ordering::SeqCst);
                            log(&format!(
                                "budget reached (${:.2}): stopping; run again to resume",
                                r.cost_usd
                            ));
                        }
                    }
                });
            }
        });
        let _ = std::fs::remove_dir_all(&scratch);
    }
}

/// One call: prepare its folder, run claude, apply the result. Returns the
/// reported cost and whether the output was written.
fn run_call(
    command: &str,
    call: Call,
    dir: &Path,
    apply_lock: &Mutex<()>,
) -> anyhow::Result<(f64, bool)> {
    std::fs::create_dir_all(dir)?;
    let has_image = call.image.is_some();
    if let Some(prepare) = call.image {
        prepare(dir)?;
    }
    let mut cmd = Command::new(command);
    cmd.args(["-p", "--model", &call.model, "--output-format", "json"])
        .args(["--json-schema", &call.schema.to_string()])
        .args(["--no-session-persistence", "--strict-mcp-config"]);
    if has_image {
        cmd.args(["--allowedTools", "Read", "--tools", "Read"]);
    } else {
        cmd.args(["--tools", ""]);
    }
    let out = run_with_timeout(cmd.current_dir(dir), &call.prompt, CALL_TIMEOUT)
        .with_context(|| format!("running {command}"))?;
    let v = parse_result(&out)?;
    let cost = v["total_cost_usd"].as_f64().unwrap_or(0.0);
    if v["is_error"].as_bool().unwrap_or(false) {
        bail!(
            "{}",
            v["result"]
                .as_str()
                .or(v["subtype"].as_str())
                .unwrap_or("failed")
        );
    }
    let structured = v
        .get("structured_output")
        .filter(|s| s.is_object())
        .context("no structured output in the reply")?;
    let _g = apply_lock.lock().unwrap();
    Ok((cost, (call.apply)(structured)?))
}

/// The JSON result: the whole output, else its last line that parses.
fn parse_result(out: &str) -> anyhow::Result<Value> {
    if let Ok(v) = serde_json::from_str::<Value>(out.trim()) {
        return Ok(v);
    }
    out.lines()
        .rev()
        .find_map(|l| {
            serde_json::from_str::<Value>(l)
                .ok()
                .filter(Value::is_object)
        })
        .with_context(|| {
            format!(
                "unreadable reply: {}",
                out.chars().take(300).collect::<String>()
            )
        })
}

fn run_with_timeout(cmd: &mut Command, stdin: &str, timeout: Duration) -> anyhow::Result<String> {
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut input = child.stdin.take().context("stdin")?;
    let text = stdin.to_string();
    let writer = std::thread::spawn(move || input.write_all(text.as_bytes()));
    let drain = |mut r: Box<dyn Read + Send>| {
        std::thread::spawn(move || {
            let mut s = String::new();
            let _ = r.read_to_string(&mut s);
            s
        })
    };
    let out = drain(Box::new(child.stdout.take().context("stdout")?));
    let err = drain(Box::new(child.stderr.take().context("stderr")?));
    let deadline = Instant::now() + timeout;
    let status = loop {
        if let Some(st) = child.try_wait()? {
            break st;
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            bail!("timed out after {}s", timeout.as_secs());
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let _ = writer.join();
    let out = out.join().unwrap_or_default();
    let err = err.join().unwrap_or_default();
    if !status.success() && out.trim().is_empty() {
        bail!("{status}: {}", err.trim());
    }
    Ok(out)
}

// ---------------------------------------------------------------- TOC

/// The PDF's outline (bookmarks), through poppler's `pdftohtml -xml`.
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
fn heading_toc(units: &[Unit]) -> Vec<TocEntry> {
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

fn keep_known(toc: Vec<TocEntry>, units: &[Unit]) -> Vec<TocEntry> {
    let locs: Vec<String> = units.iter().map(|u| u.loc.clone()).collect();
    keep_known_locs(toc, &locs)
}

/// Entries whose start exists, in book order.
fn keep_known_locs(toc: Vec<TocEntry>, locs: &[String]) -> Vec<TocEntry> {
    let mut v: Vec<(usize, TocEntry)> = toc
        .into_iter()
        .filter_map(|e| locs.iter().position(|l| *l == e.start).map(|i| (i, e)))
        .collect();
    v.sort_by_key(|(i, _)| *i);
    v.dedup_by(|a, b| a.0 == b.0 && a.1.title == b.1.title);
    v.into_iter().map(|(_, e)| e).collect()
}

// ------------------------------------------------------------ sections

/// A section to summarize: units `first..=last`.
#[derive(Debug, Clone, PartialEq)]
pub struct Planned {
    pub title: String,
    pub level: u8,
    pub first: usize,
    pub last: usize,
}

/// Cut the book into sections of at most `max` units along its TOC: a long
/// entry gives way to its children (its own pages before them become one
/// more section), a long leaf is split in parts. Pages before the first
/// entry (covers, credits) are left out.
pub fn plan_sections(toc: &[TocEntry], locs: &[String], max: usize) -> Vec<Planned> {
    let entries: Vec<(usize, &TocEntry)> = toc
        .iter()
        .filter_map(|e| locs.iter().position(|l| *l == e.start).map(|i| (i, e)))
        .collect();
    if entries.is_empty() || locs.is_empty() {
        return vec![];
    }
    struct Node {
        e: usize,
        last: usize,
        children: Vec<Node>,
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
    fn emit(n: &Node, entries: &[(usize, &TocEntry)], max: usize, out: &mut Vec<Planned>) {
        let (first, e) = entries[n.e];
        let span = n.last - first + 1;
        let mut chunk = |a: usize, b: usize, title: &str| {
            let parts = (b - a + 1).div_ceil(max);
            for k in 0..parts {
                let s = a + k * max;
                out.push(Planned {
                    title: if parts > 1 {
                        format!("{title} ({}/{parts})", k + 1)
                    } else {
                        title.to_string()
                    },
                    level: e.level,
                    first: s,
                    last: (s + max - 1).min(b),
                });
            }
        };
        if span <= max || n.children.is_empty() {
            chunk(first, n.last, &e.title);
            return;
        }
        let child_first = entries[n.children[0].e].0;
        if child_first > first {
            chunk(first, child_first - 1, &e.title);
        }
        for c in &n.children {
            emit(c, entries, max, out);
        }
    }
    let mut pos = 0;
    let mut out = Vec::new();
    // entries before a shallower one are roots too: parse until all are read
    while pos < entries.len() {
        let floor = entries[pos].1.level.saturating_sub(1);
        for n in parse(&entries, &mut pos, floor, locs.len() - 1) {
            emit(&n, &entries, max, &mut out);
        }
    }
    out
}

fn short_slug(title: &str) -> String {
    let s = tametable_core::markdown::slugify(title);
    let mut cut: String = s.chars().take(48).collect();
    while cut.ends_with('-') {
        cut.pop();
    }
    if cut.is_empty() {
        "section".into()
    } else {
        cut
    }
}

/// Merge the sections' entities into `entities.json`: one entry per folded
/// name or alias, pages in book order.
pub fn merge_entities(data: &BookData) -> anyhow::Result<bool> {
    let Ok(rd) = std::fs::read_dir(data.dir.join("sections")) else {
        return Ok(false);
    };
    let mut files: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.to_string_lossy().ends_with(".entities.json"))
        .collect();
    if files.is_empty() {
        return Ok(false);
    }
    files.sort();
    let mut merged: Vec<Entity> = Vec::new();
    let mut by_name: BTreeMap<String, usize> = BTreeMap::new();
    for f in files {
        let list: Vec<Entity> = serde_json::from_str(&std::fs::read_to_string(&f)?)
            .with_context(|| f.display().to_string())?;
        for e in list {
            let names: Vec<String> = std::iter::once(&e.name)
                .chain(&e.aliases)
                .map(|n| fold(n))
                .collect();
            match names.iter().find_map(|n| by_name.get(n).copied()) {
                Some(i) => {
                    let m = &mut merged[i];
                    for a in std::iter::once(&e.name).chain(&e.aliases) {
                        if fold(a) != fold(&m.name) && !m.aliases.iter().any(|x| fold(x) == fold(a))
                        {
                            m.aliases.push(a.clone());
                        }
                    }
                    for l in e.locs {
                        if !m.locs.contains(&l) {
                            m.locs.push(l);
                        }
                    }
                    if m.note.is_empty() {
                        m.note = e.note;
                    }
                    for n in names {
                        by_name.entry(n).or_insert(i);
                    }
                }
                None => {
                    for n in names {
                        by_name.entry(n).or_insert(merged.len());
                    }
                    merged.push(e);
                }
            }
        }
    }
    for e in &mut merged {
        e.locs.sort_by_key(|l| l.parse::<i64>().unwrap_or(i64::MAX));
    }
    merged.sort_by_key(|e| fold(&e.name));
    data.write_generated("entities.json", &serde_json::to_string_pretty(&merged)?)
}

// ------------------------------------------------------------- prompts

fn prompt_template(m: &Manifest, name: &str, default: &str) -> String {
    std::fs::read_to_string(m.root().join("library/prompts").join(format!("{name}.md")))
        .unwrap_or_else(|_| default.to_string())
}

/// Fill `{key}` placeholders, then `{text}` last (the text may hold braces).
fn fill(template: &str, vars: &[(&str, &str)], text: &str) -> String {
    let mut s = template.to_string();
    for (k, v) in vars {
        s = s.replace(&format!("{{{k}}}"), v);
    }
    s.replace("{text}", text)
}

const REPAIR: &str = "Tu transcris une page du livre « {book} » (jeu de rôle), {page}, dont le texte n'a pas pu être extrait.

Lis l'image `{file}` (dans le dossier courant) avec l'outil Read, puis transcris son texte en Markdown, fidèlement et en entier, dans sa langue, sans rien résumer, corriger ni ajouter.
- Garde les titres (#, ##), les listes, les tableaux (en Markdown) et l'ordre de lecture des colonnes.
- Omets les en-têtes et pieds de page courants, les numéros de page, les filigranes et les mentions d'achat ou de licence.
- Une illustration sans texte : une ligne « [illustration : courte description] ».
- Une page sans texte : un champ vide.

Réponds avec le champ `text`.
";

const TOC: &str = "Voici le début de chaque page du livre « {book} » (jeu de rôle), chacune précédée de son numéro entre crochets.

Retrouve sa table des matières : les titres des parties, chapitres et sections, leur niveau (1 = partie ou chapitre, 2 = section, 3 = sous-section) et le numéro de la page où chacun commence (`start`, tel qu'entre crochets). Seulement des titres visibles dans ce texte, dans l'ordre des pages ; n'invente rien. Ignore les couvertures, crédits et sommaires.

{text}
";

const SECTION: &str = "Voici la section « {title} » du livre « {book} » (jeu de rôle), de la {range}. Chaque page commence par son numéro entre crochets.

1. `summary` : résume la section en français, en 3 à 8 phrases, pour un meneur de jeu qui cherche quoi y lire : ce qu'elle apporte (règles, lieux, personnages, intrigues, ambiance). Factuel ; n'invente rien.
2. `entities` : les entités nommées qui comptent (personnages, lieux, factions, objets, créatures, événements, concepts de règles ou de l'univers). Pour chacune : `name` tel qu'écrit, `type` (personnage, lieu, faction, objet, créature, événement, concept, règle), `aliases` (ses autres noms dans le texte), `note` (une phrase, d'après le texte) et `locs` (les numéros des pages où elle apparaît, tels qu'entre crochets).

{text}
";

#[cfg(test)]
mod tests {
    use super::*;

    fn e(title: &str, level: u8, start: &str) -> TocEntry {
        TocEntry {
            title: title.into(),
            level,
            start: start.into(),
        }
    }

    #[test]
    fn outline() {
        let xml = r#"<pdf2xml><outline>
<item page="3">Partie I &amp; tout</item>
<outline>
<item page="5">Nephilim  en une phrase</item>
</outline>
<item>Sans page</item>
<item page="31">Partie II</item>
</outline><page number="1"><text>x</text></page></pdf2xml>"#;
        assert_eq!(
            parse_outline(xml),
            [
                e("Partie I & tout", 1, "3"),
                e("Nephilim en une phrase", 2, "5"),
                e("Partie II", 1, "31")
            ]
        );
    }

    #[test]
    fn sections_follow_the_toc() {
        let locs: Vec<String> = (1..=60).map(|n| n.to_string()).collect();
        let toc = [
            e("Partie I", 1, "3"),
            e("Court", 2, "5"),
            e("Long", 2, "10"),
            e("Partie II", 1, "41"),
        ];
        let plan = plan_sections(&toc, &locs, 15);
        let got: Vec<(String, usize, usize)> = plan
            .iter()
            .map(|p| (p.title.clone(), p.first + 1, p.last + 1))
            .collect();
        let want: Vec<(String, usize, usize)> = [
            // Partie I spans 3-40 (too long): its own pages, then its children
            ("Partie I", 3, 4),
            ("Court", 5, 9),
            // a long leaf is split
            ("Long (1/3)", 10, 24),
            ("Long (2/3)", 25, 39),
            ("Long (3/3)", 40, 40),
            // the last entry runs to the end of the book
            ("Partie II (1/2)", 41, 55),
            ("Partie II (2/2)", 56, 60),
        ]
        .into_iter()
        .map(|(t, a, b)| (t.to_string(), a, b))
        .collect();
        assert_eq!(got, want);
        // a TOC that starts deeper than it continues
        let plan = plan_sections(&[e("Sous", 2, "1"), e("Haut", 1, "2")], &locs[..3], 15);
        assert_eq!(plan.len(), 2);
        assert_eq!(
            (plan[0].first, plan[0].last, plan[1].first, plan[1].last),
            (0, 0, 1, 2)
        );
    }

    #[test]
    fn fill_puts_text_last() {
        assert_eq!(
            fill("{book}: {text}", &[("book", "B")], "{book}"),
            "B: {book}"
        );
    }
}
