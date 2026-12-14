//! The books of a game: rules, lore, scenarios.
//!
//! Sources in any format go through an adapter into *units* (`{loc, text}`;
//! a locator is a page number for paged sources). A quality gate flags the
//! units extraction got wrong; the LLM stages (`enrich`) transcribe those
//! from their image and add a table of contents, section summaries and a
//! glossary. Everything is indexed for French full-text search.
//!
//! - The manifest (`library.toml`) is shared by every vault of the game.
//! - Deterministic, regenerable data (extracted units, the index) lives in
//!   the user's cache dir.
//! - LLM output lives beside the manifest, in `library/<book>/`: see [`data`].

pub mod assess;
pub mod clean;
pub mod data;
pub mod enrich;
pub mod index;
pub mod manifest;
pub mod units;

use anyhow::{Context, anyhow};
use data::{BookData, Entity, Section, TocEntry};
use index::{Doc, Filters, Idx};
pub use manifest::{Book, Format, Manifest};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use units::{Method, Unit};

/// Bumped whenever what gets indexed changes, to force a rebuild.
const INDEX_VERSION: u32 = 3;

/// A book's extracted units, and whether they were extracted just now.
type Extracted = anyhow::Result<(Vec<Unit>, bool)>;

/// What the index knows about each book (`index/books.json`), so listing
/// books never has to read every unit.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BookStat {
    pub fingerprint: String,
    pub units: usize,
    /// Units the quality gate flagged for repair.
    pub flagged: usize,
    /// Near-empty pages of a textual book (art, titles): not repaired by
    /// default.
    #[serde(default)]
    pub sparse: usize,
    /// Flagged units still without a repaired text.
    pub unrepaired: usize,
    pub repaired: usize,
    pub sections: usize,
    pub entities: usize,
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
    /// Whether the source can be shown as a PDF.
    pub pdf: bool,
    pub stat: Option<BookStat>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Hit {
    pub doctype: String,
    pub book: String,
    pub book_title: String,
    pub kind: String,
    pub loc: String,
    /// `p. 42` (printed page) or `§ anchor`.
    pub label: String,
    /// Section title or entity name; empty for a unit.
    pub title: String,
    pub snippet: String,
    pub highlights: Vec<[usize; 2]>,
    pub score: f32,
    pub citation: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct EntityHit {
    pub book: String,
    pub book_title: String,
    #[serde(flatten)]
    pub entity: Entity,
}

#[derive(Debug, Serialize, Deserialize)]
struct UnitCache {
    key: String,
    units: Vec<Unit>,
}

pub struct Library {
    pub manifest: Manifest,
    /// `$XDG_CACHE_HOME/tametable/library/<hash>/`.
    pub cache: PathBuf,
    /// `<manifest dir>/library/`: what the LLM stages wrote.
    pub data: PathBuf,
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

impl Library {
    /// Load the manifest and open the index if it was built. Reading never
    /// needs pdftotext nor the LLM.
    pub fn open(manifest_file: &Path) -> anyhow::Result<Self> {
        let file = std::fs::canonicalize(manifest_file)
            .with_context(|| format!("{}", manifest_file.display()))?;
        Self::open_with_cache(manifest_file, &cache_dir(&file)?)
    }

    /// Like [`Library::open`], with the cache somewhere else (tests).
    pub fn open_with_cache(manifest_file: &Path, cache: &Path) -> anyhow::Result<Self> {
        let manifest = Manifest::load(manifest_file)?;
        let data = manifest.root().join("library");
        let idx = Idx::open(&cache.join("index")).ok();
        Ok(Library {
            manifest,
            cache: cache.to_path_buf(),
            data,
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

    pub fn book_data(&self, id: &str) -> BookData {
        BookData::new(&self.data, id)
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

    /// The extracted units as last cached (possibly stale), without repairs.
    pub fn extracted(&self, id: &str) -> anyhow::Result<Vec<Unit>> {
        let t = std::fs::read_to_string(self.unit_cache_file(id)).with_context(|| {
            format!("book {id:?} was never extracted; run `tametable library index`")
        })?;
        Ok(serde_json::from_str::<UnitCache>(&t)?.units)
    }

    /// Extract the book again if its source or the cleaning rules changed.
    /// Returns the units and whether they were (re-)extracted.
    pub fn refresh_extracted(&self, b: &Book, force: bool) -> anyhow::Result<(Vec<Unit>, bool)> {
        let key = units::source_key(&self.manifest, b)?;
        if !force
            && let Ok(t) = std::fs::read_to_string(self.unit_cache_file(&b.id))
            && let Ok(c) = serde_json::from_str::<UnitCache>(&t)
            && c.key == key
        {
            return Ok((c.units, false));
        }
        let units = units::extract(&self.manifest, b)?;
        let f = self.unit_cache_file(&b.id);
        std::fs::create_dir_all(f.parent().unwrap())?;
        let cache = UnitCache {
            key,
            units: units.clone(),
        };
        tametable_core::vault::atomic_write(&f, &serde_json::to_string(&cache)?)?;
        Ok((units, true))
    }

    /// Units with repairs applied: what everything reads.
    pub fn units(&self, id: &str) -> anyhow::Result<Vec<Unit>> {
        self.book(id)?;
        let units = self.extracted(id)?;
        Ok(overlay(units, &self.book_data(id)))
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

    /// Whether `loc` exists in the book (for checking citations).
    pub fn has_loc(&self, id: &str, loc: &str) -> bool {
        match self.stats().get(id) {
            // Paged books: any page in range; no need to read the units.
            Some(st) if loc.parse::<usize>().is_ok() => {
                let n: usize = loc.parse().unwrap();
                n >= 1 && n <= st.units
            }
            _ => self
                .extracted(id)
                .is_ok_and(|u| u.iter().any(|u| u.loc == loc)),
        }
    }

    /// The table of contents: `sections.json`, else the section files.
    pub fn toc(&self, id: &str) -> Vec<TocEntry> {
        let d = self.book_data(id);
        let toc = d.toc();
        if !toc.is_empty() {
            return toc;
        }
        d.sections()
            .into_iter()
            .map(|s| TocEntry {
                title: s.title,
                level: s.level,
                start: s.start,
            })
            .collect()
    }

    pub fn sections(&self, id: &str) -> Vec<Section> {
        self.book_data(id).sections()
    }

    /// Glossary entries named (or aliased) `name`, across books; case and
    /// accents ignored. Falls back to entries containing it.
    pub fn entity(&self, name: &str) -> Vec<EntityHit> {
        let want = fold(name);
        if want.is_empty() {
            return vec![];
        }
        let mut exact = Vec::new();
        let mut partial = Vec::new();
        for b in &self.manifest.books {
            for e in self.book_data(&b.id).entities() {
                let names: Vec<String> = std::iter::once(&e.name)
                    .chain(e.aliases.iter())
                    .map(|n| fold(n))
                    .collect();
                let hit = EntityHit {
                    book: b.id.clone(),
                    book_title: b.title.clone(),
                    entity: e,
                };
                if names.contains(&want) {
                    exact.push(hit);
                } else if names.iter().any(|n| n.contains(&want)) {
                    partial.push(hit);
                }
            }
        }
        if exact.is_empty() { partial } else { exact }
    }

    /// Every glossary entry of every book.
    pub fn glossary(&self) -> Vec<EntityHit> {
        let mut v: Vec<EntityHit> = self
            .manifest
            .books
            .iter()
            .flat_map(|b| {
                self.book_data(&b.id)
                    .entities()
                    .into_iter()
                    .map(|e| EntityHit {
                        book: b.id.clone(),
                        book_title: b.title.clone(),
                        entity: e,
                    })
            })
            .collect();
        v.sort_by_key(|h| fold(&h.entity.name));
        v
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
                    doctype: h.doctype,
                    book: h.book,
                    kind: h.kind,
                    loc: h.loc,
                    title: h.title,
                    snippet: h.snippet,
                    highlights: h.highlights,
                    score: h.score,
                }
            })
            .collect())
    }

    /// Extract what changed, apply repairs, and (re)index the books whose
    /// content changed. `log` gets one line per book.
    pub fn build(&mut self, force: bool, log: &mut dyn FnMut(&str)) -> anyhow::Result<()> {
        let idx = Idx::open_or_create(&self.cache.join("index"))?;
        let mut writer = idx.writer()?;
        let mut stats = if force { BTreeMap::new() } else { self.stats() };
        let mut changed = false;
        let extracted = self.extract_all(force);
        for (b, result) in self.manifest.books.iter().zip(extracted) {
            let (extracted, fresh) = match result {
                Ok(r) => r,
                // The source changed but cannot be extracted again (no
                // pdftotext here, say): the last extraction is better than
                // nothing.
                Err(e) if self.extracted(&b.id).is_ok() => {
                    log(&format!("{}: {e:#}; keeping the last extraction", b.id));
                    (self.extracted(&b.id)?, false)
                }
                Err(e) => {
                    log(&format!("{}: {e:#}", b.id));
                    let st = stats.entry(b.id.clone()).or_default();
                    st.error = Some(format!("{e:#}"));
                    continue;
                }
            };
            let data = self.book_data(&b.id);
            let fingerprint = tametable_core::markdown::content_hash(&format!(
                "{INDEX_VERSION}\n{}\n{}\n{}",
                units::source_key(&self.manifest, b).unwrap_or_default(),
                data.fingerprint(),
                b.kind,
            ));
            if !fresh
                && stats
                    .get(&b.id)
                    .is_some_and(|s| s.fingerprint == fingerprint && s.error.is_none())
            {
                continue;
            }
            let units = overlay(extracted, &data);
            let sections = data.sections();
            let entities = data.entities();
            index::delete_book(&writer, &idx.f, &b.id);
            index_book(&writer, &idx.f, b, &units, &sections, &entities)?;
            changed = true;
            let st = BookStat {
                fingerprint,
                ..BookStat::of(&units, sections.len(), entities.len())
            };
            log(&format!(
                "{}: {} units, {} flagged, {} sparse, {} repaired, {} sections, {} entities",
                b.id, st.units, st.flagged, st.sparse, st.repaired, st.sections, st.entities
            ));
            stats.insert(b.id.clone(), st);
        }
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
    /// `refresh_extracted` for every book, a few at a time (pdftotext is
    /// slow on big scans). Results in manifest order.
    fn extract_all(&self, force: bool) -> Vec<Extracted> {
        let books = &self.manifest.books;
        let jobs = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(2)
            .clamp(1, 8);
        let next = std::sync::atomic::AtomicUsize::new(0);
        let results: Vec<std::sync::Mutex<Option<Extracted>>> =
            books.iter().map(|_| std::sync::Mutex::new(None)).collect();
        std::thread::scope(|s| {
            for _ in 0..jobs.min(books.len()) {
                s.spawn(|| {
                    loop {
                        let i = next.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                        let Some(b) = books.get(i) else { break };
                        *results[i].lock().unwrap() = Some(self.refresh_extracted(b, force));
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

impl BookStat {
    fn of(units: &[Unit], sections: usize, entities: usize) -> Self {
        let repair = |u: &&Unit| u.flag.is_some_and(|f| f.needs_repair());
        BookStat {
            fingerprint: String::new(),
            units: units.len(),
            flagged: units.iter().filter(repair).count(),
            sparse: units
                .iter()
                .filter(|u| u.flag == Some(assess::Flag::Sparse))
                .count(),
            unrepaired: units
                .iter()
                .filter(repair)
                .filter(|u| u.method == Method::Extracted)
                .count(),
            repaired: units
                .iter()
                .filter(|u| u.method != Method::Extracted)
                .count(),
            sections,
            entities,
            error: None,
        }
    }
}

/// Book-level quality verdicts, then repaired text replaces the extracted
/// one.
fn overlay(mut units: Vec<Unit>, data: &BookData) -> Vec<Unit> {
    assess::reclassify(&mut units);
    let repaired = data.all_repaired();
    if repaired.is_empty() {
        return units;
    }
    for u in &mut units {
        if let Some((text, method)) = repaired.get(&u.loc) {
            u.text = text.clone();
            u.method = *method;
        }
    }
    units
}

fn index_book(
    w: &tantivy::IndexWriter,
    f: &index::Fields,
    b: &Book,
    units: &[Unit],
    sections: &[Section],
    entities: &[Entity],
) -> anyhow::Result<()> {
    let ord_of = |loc: &str| units.iter().position(|u| u.loc == loc).unwrap_or(0) as u64;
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
    for s in sections {
        let text = format!("{}\n\n{}", s.summary, s.entities.join(", "));
        index::add(
            w,
            f,
            &Doc {
                doctype: "section",
                book: &b.id,
                kind: &b.kind,
                loc: &s.start,
                ord: ord_of(&s.start),
                title: &s.title,
                text: &text,
            },
        )?;
    }
    for e in entities {
        let loc = e.locs.first().map(String::as_str).unwrap_or("");
        let text = format!("{}\n{}\n{}", e.aliases.join(", "), e.kind, e.note);
        index::add(
            w,
            f,
            &Doc {
                doctype: "entity",
                book: &b.id,
                kind: &b.kind,
                loc,
                ord: ord_of(loc),
                title: &e.name,
                text: &text,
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
