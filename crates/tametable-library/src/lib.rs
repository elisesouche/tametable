//! The books of a game: rules, lore, scenarios.
//!
//! Sources in any format go through an adapter into *units* (`{loc, text}`;
//! a locator is a page number for paged sources). A quality gate flags the
//! units extraction got wrong, and OCR reads those from their image. Units
//! are indexed for French full-text search, and a book is cut along its
//! table of contents into *sections* that the UI opens like records. No LLM
//! is involved anywhere in this crate.
//!
//! - The manifest (`library.toml`) is shared by every vault of the game.
//! - Everything derived (units, outline, index) is regenerable and lives in
//!   the user's cache dir.
//! - The only file the GM may write is `library/<book>/sections.json`
//!   beside the manifest: a table of contents that replaces the PDF's own.

pub mod assess;
pub mod clean;
pub mod doc;
pub mod index;
pub mod layout;
pub mod manifest;
pub mod toc;
pub mod units;

use anyhow::{Context, anyhow};
use doc::{Composed, DocSection, MAX_PAGES, PageMark};
use index::{Doc, Filters, Idx};
pub use manifest::{Book, Format, Manifest};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use toc::TocEntry;
use units::{Extraction, Method, Ocr, Unit};

/// Bumped whenever what gets indexed changes, to force a rebuild.
const INDEX_VERSION: u32 = 4;

/// What the index knows about each book (`index/books.json`), so listing
/// books never has to read every unit.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BookStat {
    pub fingerprint: String,
    pub units: usize,
    /// Units whose text is still bad after OCR (or that OCR never saw).
    #[serde(default)]
    pub unreadable: usize,
    /// Near-empty pages (art, titles): nothing to read.
    #[serde(default)]
    pub sparse: usize,
    /// Units whose text came from OCR.
    #[serde(default)]
    pub ocr: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct BookInfo {
    pub id: String,
    pub title: String,
    pub kind: String,
    pub format: Format,
    pub page_offset: i64,
    /// Whether the source is a PDF an external viewer can open.
    pub pdf: bool,
    pub stat: Option<BookStat>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Hit {
    pub book: String,
    pub book_title: String,
    pub kind: String,
    pub loc: String,
    /// `p. 42` (printed page) or `§ anchor`.
    pub label: String,
    pub snippet: String,
    pub highlights: Vec<[usize; 2]>,
    pub score: f32,
    pub citation: String,
}

/// A neighbour section, for next/previous.
#[derive(Debug, Clone, Serialize)]
pub struct SectionRef {
    pub slug: String,
    pub title: String,
}

/// One section of a book, composed.
#[derive(Debug, Clone, Serialize)]
pub struct BookDoc {
    pub book: String,
    pub section: DocSection,
    /// Position of the section in the book (0-based) and how many there are.
    pub index: usize,
    pub count: usize,
    pub text: String,
    pub pages: Vec<PageMark>,
    pub prev: Option<SectionRef>,
    pub next: Option<SectionRef>,
}

#[derive(Debug, Serialize, Deserialize)]
struct UnitCache {
    key: String,
    units: Vec<Unit>,
}

/// What reading the structure of a book needs, without its text
/// (`units/<book>.meta.json`).
#[derive(Debug, Default, Serialize, Deserialize)]
struct Meta {
    key: String,
    locs: Vec<String>,
    outline: Vec<TocEntry>,
}

/// A book extracted just now, or found in the cache.
struct Fresh {
    units: Vec<Unit>,
    fresh: bool,
    notes: Vec<String>,
}

pub struct Library {
    pub manifest: Manifest,
    /// `$XDG_CACHE_HOME/tametable/library/<hash>/`.
    pub cache: PathBuf,
    /// `<manifest dir>/library/`: the GM's `<book>/sections.json`.
    pub data: PathBuf,
    /// Reads the pages the text layer got wrong.
    pub ocr: Option<Ocr>,
    idx: Option<Idx>,
}

/// `$XDG_CACHE_HOME/tametable/library/<hash of the manifest path>`.
pub fn cache_dir(manifest: &Path) -> anyhow::Result<PathBuf> {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
        .ok_or_else(|| anyhow!("no HOME or XDG_CACHE_HOME"))?;
    let key = tametable_core::markdown::content_hash(&manifest.to_string_lossy());
    Ok(base.join("tametable").join("library").join(key))
}

pub fn citation(book: &str, loc: &str) -> String {
    format!("[[book:{book}#{loc}]]")
}

/// The OCR to use: the settings' (`[library] ocr = [...]`, empty to turn it
/// off), else tesseract when it is installed.
fn configured_ocr() -> Option<Ocr> {
    match tametable_core::Settings::load()
        .ok()
        .and_then(|s| s.library.ocr)
    {
        Some(argv) if argv.is_empty() => None,
        Some(argv) => Some(Ocr { argv }),
        None => Ocr::detect(),
    }
}

impl Library {
    /// Load the manifest and open the index if it was built. Reading never
    /// needs pdftotext nor OCR.
    pub fn open(manifest_file: &Path) -> anyhow::Result<Self> {
        let file = std::fs::canonicalize(manifest_file)
            .with_context(|| format!("{}", manifest_file.display()))?;
        let mut lib = Self::open_with_cache(manifest_file, &cache_dir(&file)?)?;
        lib.ocr = configured_ocr();
        Ok(lib)
    }

    /// Like [`Library::open`], with the cache somewhere else and no OCR
    /// unless set (tests).
    pub fn open_with_cache(manifest_file: &Path, cache: &Path) -> anyhow::Result<Self> {
        let manifest = Manifest::load(manifest_file)?;
        let data = manifest.root().join("library");
        let idx = Idx::open(&cache.join("index")).ok();
        Ok(Library {
            manifest,
            cache: cache.to_path_buf(),
            data,
            ocr: None,
            idx,
        })
    }

    pub fn indexed(&self) -> bool {
        self.idx.is_some()
    }

    pub fn book(&self, id: &str) -> anyhow::Result<&Book> {
        self.manifest
            .book(id)
            .ok_or_else(|| anyhow!("no book {id:?} in the library"))
    }

    pub fn books(&self) -> Vec<BookInfo> {
        let stats = self.stats();
        self.manifest
            .books
            .iter()
            .map(|b| {
                let format = b.format(self.manifest.root());
                BookInfo {
                    id: b.id.clone(),
                    title: b.title.clone(),
                    kind: b.kind.clone(),
                    format,
                    page_offset: b.page_offset,
                    pdf: format == Format::Pdf,
                    stat: stats.get(&b.id).cloned(),
                }
            })
            .collect()
    }

    /// The PDF of a book, for an external viewer. None for other formats.
    pub fn pdf_path(&self, id: &str) -> anyhow::Result<Option<PathBuf>> {
        let b = self.book(id)?;
        Ok((b.format(self.manifest.root()) == Format::Pdf).then(|| self.manifest.source(b)))
    }

    fn stats_file(&self) -> PathBuf {
        self.cache.join("index").join("books.json")
    }

    pub fn stats(&self) -> BTreeMap<String, BookStat> {
        std::fs::read_to_string(self.stats_file())
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    fn unit_cache_file(&self, id: &str) -> PathBuf {
        self.cache.join("units").join(format!("{id}.json"))
    }

    fn meta_file(&self, id: &str) -> PathBuf {
        self.cache.join("units").join(format!("{id}.meta.json"))
    }

    fn meta(&self, id: &str) -> Option<Meta> {
        let t = std::fs::read_to_string(self.meta_file(id)).ok()?;
        serde_json::from_str(&t).ok()
    }

    /// The units as last extracted (possibly stale).
    pub fn units(&self, id: &str) -> anyhow::Result<Vec<Unit>> {
        self.book(id)?;
        let t = std::fs::read_to_string(self.unit_cache_file(id)).with_context(|| {
            format!("book {id:?} was never extracted; run `tametable library index`")
        })?;
        Ok(serde_json::from_str::<UnitCache>(&t)?.units)
    }

    /// Extract the book again if its source, the cleaning rules or the
    /// available OCR changed.
    fn refresh(&self, b: &Book, force: bool, watch: &Watch) -> anyhow::Result<Fresh> {
        let key = units::source_key(&self.manifest, b, self.ocr.as_ref())?;
        if !force
            && let Ok(t) = std::fs::read_to_string(self.unit_cache_file(&b.id))
            && let Ok(c) = serde_json::from_str::<UnitCache>(&t)
            && c.key == key
            && self.meta(&b.id).is_some_and(|m| m.key == key)
        {
            return Ok(Fresh {
                units: c.units,
                fresh: false,
                notes: vec![],
            });
        }
        let Extraction {
            units,
            outline,
            notes,
        } = units::extract_with(
            &self.manifest,
            b,
            self.ocr.as_ref(),
            &|step, done, total| {
                watch.step(&b.id, step, done, total);
                !watch.cancelled()
            },
        )?;
        // a stopped OCR is half done: do not cache it as if it were whole
        if watch.cancelled() {
            anyhow::bail!("stopped");
        }
        let f = self.unit_cache_file(&b.id);
        std::fs::create_dir_all(f.parent().unwrap())?;
        let meta = Meta {
            key: key.clone(),
            locs: units.iter().map(|u| u.loc.clone()).collect(),
            outline,
        };
        let cache = UnitCache {
            key,
            units: units.clone(),
        };
        tametable_core::vault::atomic_write(&f, &serde_json::to_string(&cache)?)?;
        tametable_core::vault::atomic_write(
            &self.meta_file(&b.id),
            &serde_json::to_string(&meta)?,
        )?;
        Ok(Fresh {
            units,
            fresh: true,
            notes,
        })
    }

    /// `count` units starting at `loc`.
    pub fn read(&self, id: &str, loc: &str, count: usize) -> anyhow::Result<Vec<Unit>> {
        let units = self.units(id)?;
        let i = units
            .iter()
            .position(|u| u.loc == loc)
            .ok_or_else(|| anyhow!("book {id:?} has no locator {loc:?}"))?;
        Ok(units.into_iter().skip(i).take(count.max(1)).collect())
    }

    /// The locators of the units a section covers.
    pub fn section_locs(&self, id: &str, slug: &str) -> anyhow::Result<Vec<String>> {
        let meta = self
            .meta(id)
            .ok_or_else(|| anyhow!("book {id:?} was never extracted"))?;
        let s = self
            .docs(id)?
            .into_iter()
            .find(|s| s.slug == slug)
            .ok_or_else(|| anyhow!("book {id:?} has no section {slug:?}"))?;
        Ok(meta.locs[s.first..=s.last.min(meta.locs.len() - 1)].to_vec())
    }

    /// Whether `loc` exists in the book (for checking citations).
    pub fn has_loc(&self, id: &str, loc: &str) -> bool {
        match self.stats().get(id) {
            // Paged books: any page in range; no need to read the units.
            Some(st) if loc.parse::<usize>().is_ok() => {
                let n: usize = loc.parse().unwrap();
                n >= 1 && n <= st.units
            }
            _ => self
                .meta(id)
                .is_some_and(|m| m.locs.iter().any(|l| l == loc)),
        }
    }

    /// The table of contents: the GM's `sections.json` when there is one,
    /// else what the source carries (PDF bookmarks, headings).
    pub fn toc(&self, id: &str) -> Vec<TocEntry> {
        let Some(meta) = self.meta(id) else {
            return vec![];
        };
        let own = toc::read_override(&self.data.join(id));
        if own.is_empty() {
            meta.outline
        } else {
            toc::keep_known(own, &meta.locs)
        }
    }

    /// The sections of a book, in reading order.
    pub fn docs(&self, id: &str) -> anyhow::Result<Vec<DocSection>> {
        let b = self.book(id)?;
        let meta = self.meta(id).ok_or_else(|| {
            anyhow!("book {id:?} was never extracted; run `tametable library index`")
        })?;
        Ok(doc::sections(
            &self.toc(id),
            &meta.locs,
            MAX_PAGES,
            b.page_offset,
        ))
    }

    /// A section composed into one document: the one called `section`, else
    /// the one that holds `loc`, else the first.
    pub fn doc(
        &self,
        id: &str,
        section: Option<&str>,
        loc: Option<&str>,
    ) -> anyhow::Result<BookDoc> {
        let sections = self.docs(id)?;
        let at = match (section, loc) {
            (Some(slug), _) => sections
                .iter()
                .position(|s| s.slug == slug)
                .ok_or_else(|| anyhow!("book {id:?} has no section {slug:?}"))?,
            (None, Some(loc)) => {
                let meta = self
                    .meta(id)
                    .ok_or_else(|| anyhow!("book {id:?} was never extracted"))?;
                let i = meta
                    .locs
                    .iter()
                    .position(|l| l == loc)
                    .ok_or_else(|| anyhow!("book {id:?} has no locator {loc:?}"))?;
                let s = doc::section_of(&sections, i)
                    .ok_or_else(|| anyhow!("book {id:?} has no section holding {loc:?}"))?;
                sections.iter().position(|x| x.slug == s.slug).unwrap_or(0)
            }
            (None, None) => 0,
        };
        let section = sections
            .get(at)
            .ok_or_else(|| anyhow!("book {id:?} has no text"))?;
        let units = self.units(id)?;
        let prose = matches!(
            self.book(id)?.format(self.manifest.root()),
            Format::Pdf | Format::Images
        );
        let Composed { text, pages } = doc::compose(&units, section, prose);
        let near = |s: &DocSection| SectionRef {
            slug: s.slug.clone(),
            title: s.title.clone(),
        };
        Ok(BookDoc {
            book: id.to_string(),
            index: at,
            count: sections.len(),
            text,
            pages,
            prev: at.checked_sub(1).and_then(|i| sections.get(i)).map(near),
            next: sections.get(at + 1).map(near),
            section: section.clone(),
        })
    }

    pub fn search(&self, q: &str, filters: &Filters, limit: usize) -> anyhow::Result<Vec<Hit>> {
        let idx = self
            .idx
            .as_ref()
            .ok_or_else(|| anyhow!("the library is not indexed; run `tametable library index`"))?;
        let raw = index::search(idx, q, filters, limit)?;
        Ok(raw
            .into_iter()
            .map(|h| {
                let b = self.manifest.book(&h.book);
                Hit {
                    label: b
                        .map(|b| units::loc_label(b, &h.loc))
                        .unwrap_or_else(|| h.loc.clone()),
                    book_title: b.map(|b| b.title.clone()).unwrap_or_default(),
                    citation: citation(&h.book, &h.loc),
                    book: h.book,
                    kind: h.kind,
                    loc: h.loc,
                    snippet: h.snippet,
                    highlights: h.highlights,
                    score: h.score,
                }
            })
            .collect())
    }

    /// Extract what changed (OCR included) and (re)index the books whose
    /// content changed. `log` gets one line per book, and the notes
    /// extraction made.
    pub fn build(&mut self, force: bool, log: &mut dyn FnMut(&str)) -> anyhow::Result<()> {
        self.build_with(force, log, &Watch::quiet())
    }

    /// [`build`](Self::build), reporting its progress to `watch` and
    /// stopping when it is cancelled (books extracted by then are kept).
    pub fn build_with(
        &mut self,
        force: bool,
        log: &mut dyn FnMut(&str),
        watch: &Watch,
    ) -> anyhow::Result<()> {
        let idx = Idx::open_or_create(&self.cache.join("index"))?;
        let mut writer = idx.writer()?;
        let mut stats = if force { BTreeMap::new() } else { self.stats() };
        let mut changed = false;
        watch.update(|p| {
            p.phase = "extracting";
            p.books = self.manifest.books.len();
        });
        let extracted = self.extract_all(force, watch);
        if watch.cancelled() {
            anyhow::bail!("stopped");
        }
        watch.update(|p| {
            p.phase = "indexing";
            p.done = 0;
            p.active.clear();
        });
        for (b, result) in self.manifest.books.iter().zip(extracted) {
            let Fresh {
                units,
                fresh,
                notes,
            } = match result {
                Ok(r) => r,
                // The source changed but cannot be extracted again (no
                // pdftotext here, say): the last extraction is better than
                // nothing.
                Err(e) if self.units(&b.id).is_ok() => {
                    log(&format!("{}: {e:#}; keeping the last extraction", b.id));
                    Fresh {
                        units: self.units(&b.id)?,
                        fresh: false,
                        notes: vec![],
                    }
                }
                Err(e) => {
                    log(&format!("{}: {e:#}", b.id));
                    let st = stats.entry(b.id.clone()).or_default();
                    st.error = Some(format!("{e:#}"));
                    continue;
                }
            };
            for n in &notes {
                log(n);
            }
            watch.update(|p| p.done += 1);
            let fingerprint = tametable_core::markdown::content_hash(&format!(
                "{INDEX_VERSION}\n{}\n{}",
                units::source_key(&self.manifest, b, self.ocr.as_ref()).unwrap_or_default(),
                b.kind,
            ));
            if !fresh
                && stats
                    .get(&b.id)
                    .is_some_and(|s| s.fingerprint == fingerprint && s.error.is_none())
            {
                continue;
            }
            index::delete_book(&writer, &idx.f, &b.id);
            index_book(&writer, &idx.f, b, &units)?;
            changed = true;
            let st = BookStat {
                fingerprint,
                ..BookStat::of(&units)
            };
            log(&format!(
                "{}: {} units, {} unreadable, {} sparse, {} from OCR",
                b.id, st.units, st.unreadable, st.sparse, st.ocr
            ));
            stats.insert(b.id.clone(), st);
        }
        watch.update(|p| {
            p.phase = "saving";
            p.done = p.books;
        });
        // Books gone from the manifest.
        let gone: Vec<String> = stats
            .keys()
            .filter(|id| self.manifest.book(id).is_none())
            .cloned()
            .collect();
        for id in gone {
            index::delete_book(&writer, &idx.f, &id);
            stats.remove(&id);
            changed = true;
        }
        if changed || force {
            writer.commit()?;
        }
        drop(writer);
        tametable_core::vault::atomic_write(
            &self.stats_file(),
            &serde_json::to_string_pretty(&stats)?,
        )?;
        idx.reader.reload()?;
        self.idx = Some(idx);
        Ok(())
    }
}

impl Library {
    /// `refresh` for every book, a few at a time (pdftotext is slow on big
    /// scans, OCR slower). Results in manifest order.
    fn extract_all(&self, force: bool, watch: &Watch) -> Vec<anyhow::Result<Fresh>> {
        let books = &self.manifest.books;
        let jobs = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(2)
            .clamp(1, 8);
        let next = std::sync::atomic::AtomicUsize::new(0);
        let results: Vec<std::sync::Mutex<Option<anyhow::Result<Fresh>>>> =
            books.iter().map(|_| std::sync::Mutex::new(None)).collect();
        std::thread::scope(|s| {
            for _ in 0..jobs.min(books.len()) {
                s.spawn(|| {
                    loop {
                        let i = next.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                        let Some(b) = books.get(i) else { break };
                        let r = if watch.cancelled() {
                            Err(anyhow::anyhow!("stopped"))
                        } else {
                            self.refresh(b, force, watch)
                        };
                        watch.finish(&b.id);
                        *results[i].lock().unwrap() = Some(r);
                    }
                });
            }
        });
        results
            .into_iter()
            .map(|m| m.into_inner().unwrap().expect("every book was extracted"))
            .collect()
    }
}

/// What a build is doing, for a progress display.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Progress {
    /// `extracting`, `indexing` or `saving`.
    pub phase: &'static str,
    /// Books in the manifest, and how many are through the current phase.
    pub books: usize,
    pub done: usize,
    /// The books being extracted right now.
    pub active: Vec<Active>,
}

impl Progress {
    /// One line for a terminal: `extracting 12/46 books: les_rc OCR 14/60, …`.
    pub fn line(&self) -> String {
        let mut s = format!("{} {}/{} books", self.phase, self.done, self.books);
        for (i, a) in self.active.iter().enumerate() {
            s.push_str(if i == 0 { ": " } else { ", " });
            s.push_str(&format!("{} {}", a.book, a.step));
            if a.total > 0 {
                s.push_str(&format!(" {}/{}", a.done, a.total));
            }
        }
        s
    }
}

/// One book being extracted: its step, and how far along it is.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Active {
    pub book: String,
    /// `reading text`, `OCR` or `outline`.
    pub step: &'static str,
    pub done: usize,
    /// 0 when the step has no count.
    pub total: usize,
}

/// Where a build reports its [`Progress`], and where it can be told to stop.
pub struct Watch<'a> {
    sink: &'a (dyn Fn(&Progress) + Sync),
    cancel: Option<&'a std::sync::atomic::AtomicBool>,
    state: std::sync::Mutex<Progress>,
}

fn no_sink(_: &Progress) {}

impl<'a> Watch<'a> {
    pub fn new(
        sink: &'a (dyn Fn(&Progress) + Sync),
        cancel: Option<&'a std::sync::atomic::AtomicBool>,
    ) -> Self {
        Watch {
            sink,
            cancel,
            state: Default::default(),
        }
    }

    /// Reports nothing and never stops.
    pub fn quiet() -> Watch<'static> {
        Watch::new(&no_sink, None)
    }

    pub fn cancelled(&self) -> bool {
        self.cancel
            .is_some_and(|c| c.load(std::sync::atomic::Ordering::SeqCst))
    }

    fn update(&self, f: impl FnOnce(&mut Progress)) {
        let mut p = self.state.lock().unwrap();
        f(&mut p);
        (self.sink)(&p);
    }

    fn step(&self, book: &str, step: &'static str, done: usize, total: usize) {
        self.update(|p| match p.active.iter_mut().find(|a| a.book == book) {
            Some(a) => (a.step, a.done, a.total) = (step, done, total),
            None => p.active.push(Active {
                book: book.to_string(),
                step,
                done,
                total,
            }),
        });
    }

    /// A book is through extraction (read from the cache, or extracted).
    fn finish(&self, book: &str) {
        self.update(|p| {
            p.active.retain(|a| a.book != book);
            p.done += 1;
        });
    }
}

impl BookStat {
    fn of(units: &[Unit]) -> Self {
        BookStat {
            fingerprint: String::new(),
            units: units.len(),
            unreadable: units
                .iter()
                .filter(|u| u.flag.is_some_and(|f| f.needs_repair()))
                .count(),
            sparse: units
                .iter()
                .filter(|u| u.flag == Some(assess::Flag::Sparse))
                .count(),
            ocr: units.iter().filter(|u| u.method == Method::Ocr).count(),
            error: None,
        }
    }
}

fn index_book(
    w: &tantivy::IndexWriter,
    f: &index::Fields,
    b: &Book,
    units: &[Unit],
) -> anyhow::Result<()> {
    for (i, u) in units.iter().enumerate() {
        if u.text.trim().is_empty() {
            continue;
        }
        index::add(
            w,
            f,
            &Doc {
                doctype: "unit",
                book: &b.id,
                kind: &b.kind,
                loc: &u.loc,
                ord: i as u64,
                title: "",
                text: &u.text,
            },
        )?;
    }
    Ok(())
}

/// Case- and accent-folded, whitespace-normalized.
pub fn fold(s: &str) -> String {
    deunicode::deunicode(s)
        .to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}
