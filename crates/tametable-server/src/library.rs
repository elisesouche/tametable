//! The game's books, through the vault's `library = "…/library.toml"`.
//!
//! The library is opened lazily and reopened when the vault's config points
//! elsewhere or the manifest changes. On start and on vault switch, a
//! background build re-indexes the books that changed (fast when nothing
//! did). Search and reading never need pdftotext nor OCR.

use super::{ApiError, ApiResult, AppState, reply};
use crate::chat::same_machine;
use axum::{
    Json,
    extract::{Query, State},
    http::{HeaderMap, StatusCode},
};
use serde::Deserialize;
use serde_json::json;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::SystemTime;
use tametable_core::Issue;
use tametable_core::Settings;
use tametable_library::doc::DocSection;
use tametable_library::{Library, Progress, Watch, index::Filters};

#[derive(Default)]
pub struct LibrarySlot {
    /// The manifest the library was opened from, and its mtime then.
    key: Option<(PathBuf, Option<SystemTime>)>,
    lib: Option<Arc<Library>>,
    error: Option<String>,
    building: bool,
    /// When the running build started, and what it is doing.
    started: Option<std::time::Instant>,
    progress: Option<Progress>,
    /// The last task started from the UI (re-index), running or done.
    job: Option<Job>,
}

fn mtime(p: &std::path::Path) -> Option<SystemTime> {
    std::fs::metadata(p).and_then(|m| m.modified()).ok()
}

/// The vault's library, if it has one. Errors (a broken manifest) are kept
/// and reported, not fatal.
pub async fn current(s: &AppState) -> Result<Option<Arc<Library>>, String> {
    let path = {
        let v = s.vault.read().await;
        if v.is_placeholder() {
            return Ok(None);
        }
        v.config.library_path(&v.root)
    };
    let Some(path) = path else {
        let mut slot = s.library.lock().unwrap();
        slot.key = None;
        slot.lib = None;
        slot.error = None;
        return Ok(None);
    };
    let key = (path.clone(), mtime(&path));
    {
        let slot = s.library.lock().unwrap();
        if slot.key.as_ref() == Some(&key) {
            return match (&slot.lib, &slot.error) {
                (Some(l), _) => Ok(Some(l.clone())),
                (None, Some(e)) => Err(e.clone()),
                (None, None) => Ok(None),
            };
        }
    }
    let opened = tokio::task::spawn_blocking(move || Library::open(&path))
        .await
        .map_err(|e| e.to_string())?;
    let mut slot = s.library.lock().unwrap();
    slot.key = Some(key);
    match opened {
        Ok(l) => {
            let l = Arc::new(l);
            slot.lib = Some(l.clone());
            slot.error = None;
            Ok(Some(l))
        }
        Err(e) => {
            slot.lib = None;
            slot.error = Some(format!("{e:#}"));
            Err(format!("{e:#}"))
        }
    }
}

/// Re-index what changed, in the background. The next request reopens the
/// library, so it sees an index that did not exist before.
pub fn spawn_build(s: AppState) {
    tokio::spawn(async move {
        let Ok(Some(lib)) = current(&s).await else {
            return;
        };
        let file = lib.manifest.file.clone();
        drop(lib);
        {
            let mut slot = s.library.lock().unwrap();
            if slot.building {
                return;
            }
            slot.building = true;
            slot.started = Some(std::time::Instant::now());
        }
        let slot = s.library.clone();
        let res = tokio::task::spawn_blocking(move || {
            let mut lib = Library::open(&file)?;
            let sink = progress_sink(slot);
            lib.build_with(
                false,
                &mut |l| tracing::info!("library: {l}"),
                &Watch::new(&sink, None),
            )
        })
        .await;
        let mut slot = s.library.lock().unwrap();
        slot.building = false;
        slot.started = None;
        slot.progress = None;
        slot.key = None;
        match res {
            Ok(Ok(())) => {}
            Ok(Err(e)) => tracing::warn!("library index: {e:#}"),
            Err(e) => tracing::warn!("library index: {e}"),
        }
    });
}

/// `[[book:…]]` citations to books or locators the library lacks.
pub async fn book_ref_issues(s: &AppState) -> Vec<Issue> {
    let refs: Vec<(String, String, Option<String>)> = {
        let v = s.vault.read().await;
        v.records
            .values()
            .flat_map(|r| {
                r.book_links()
                    .map(|(b, loc)| (r.id.clone(), b.to_string(), loc.map(str::to_string)))
                    .collect::<Vec<_>>()
            })
            .collect()
    };
    if refs.is_empty() {
        return vec![];
    }
    let lib = current(s).await.ok().flatten();
    refs.into_iter()
        .filter(|(_, book, loc)| match &lib {
            // Without a library, every citation is dangling.
            None => true,
            Some(l) => {
                l.manifest.book(book).is_none()
                    || loc.as_ref().is_some_and(|loc| !l.has_loc(book, loc))
            }
        })
        .map(|(from, book, loc)| Issue::BadBookRef {
            from,
            target: match loc {
                Some(loc) => format!("book:{book}#{loc}"),
                None => format!("book:{book}"),
            },
        })
        .collect()
}

async fn need(s: &AppState) -> Result<Arc<Library>, ApiError> {
    match current(s).await {
        Ok(Some(l)) => Ok(l),
        Ok(None) => Err(ApiError::new(
            StatusCode::NOT_FOUND,
            "this vault has no library (set `library = \"…/library.toml\"` in .tametable/config.toml)",
        )),
        Err(e) => Err(ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, e)),
    }
}

/// Run blocking library code off the async runtime.
async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> anyhow::Result<T> + Send + 'static,
) -> Result<T, ApiError> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, e))?
        .map_err(ApiError::bad_request)
}

/// `GET /api/library`: the books and their state. `library: null` when the
/// vault has none, so the UI can hide the tab without an error.
pub(crate) async fn overview(State(s): State<AppState>) -> ApiResult {
    let building = s.library.lock().unwrap().building;
    match current(&s).await {
        Ok(None) => reply(json!({ "library": null })),
        Err(e) => reply(json!({ "library": null, "error": e })),
        Ok(Some(l)) => {
            let books = blocking({
                let l = l.clone();
                move || Ok(l.books())
            })
            .await?;
            reply(json!({
                "library": {
                    "name": l.manifest.name,
                    "manifest": l.manifest.file,
                    "indexed": l.indexed(),
                    "building": building,
                    "books": books,
                }
            }))
        }
    }
}

#[derive(Deserialize)]
pub(crate) struct SearchQuery {
    q: String,
    book: Option<String>,
    kind: Option<String>,
    limit: Option<usize>,
}

/// `GET /api/library/search?q=&book=&kind=&limit=`.
pub(crate) async fn search(State(s): State<AppState>, Query(q): Query<SearchQuery>) -> ApiResult {
    let l = need(&s).await?;
    let hits = blocking(move || {
        let f = Filters {
            book: q.book.as_deref(),
            kind: q.kind.as_deref(),
        };
        l.search(&q.q, &f, q.limit.unwrap_or(30).min(200))
    })
    .await?;
    reply(hits)
}

#[derive(Deserialize)]
pub(crate) struct DocsQuery {
    /// One book; every book when absent.
    book: Option<String>,
}

/// A section, with the book it belongs to.
#[derive(serde::Serialize)]
struct SectionOf<'a> {
    book: &'a str,
    #[serde(flatten)]
    section: &'a DocSection,
}

/// `GET /api/library/docs?book=`: the sections of a book (or of all books),
/// in reading order. A section opens in the editor as `book:<book>/<slug>`.
pub(crate) async fn docs(State(s): State<AppState>, Query(q): Query<DocsQuery>) -> ApiResult {
    let l = need(&s).await?;
    let out = blocking(move || {
        let ids: Vec<String> = match &q.book {
            Some(b) => vec![l.book(b)?.id.clone()],
            None => l.manifest.books.iter().map(|b| b.id.clone()).collect(),
        };
        let mut out = Vec::new();
        for id in ids {
            // a book that was never extracted has no sections yet
            let Ok(sections) = l.docs(&id) else { continue };
            for section in &sections {
                out.push(serde_json::to_value(SectionOf { book: &id, section })?);
            }
        }
        Ok(out)
    })
    .await?;
    reply(out)
}

#[derive(Deserialize)]
pub(crate) struct DocQuery {
    book: String,
    /// A section slug; else the section holding `loc`; else the first.
    section: Option<String>,
    loc: Option<String>,
}

/// `GET /api/library/doc?book=&section=|loc=`: one section composed as a
/// Markdown text, with where each page starts.
pub(crate) async fn doc(State(s): State<AppState>, Query(q): Query<DocQuery>) -> ApiResult {
    let l = need(&s).await?;
    let out = blocking(move || l.doc(&q.book, q.section.as_deref(), q.loc.as_deref())).await?;
    reply(out)
}

#[derive(Deserialize)]
pub(crate) struct CitedQuery {
    book: String,
    section: String,
}

/// `GET /api/library/citations?book=&section=`: the records that cite a
/// page of this section (`[[book:id#loc]]`).
pub(crate) async fn citations(State(s): State<AppState>, Query(q): Query<CitedQuery>) -> ApiResult {
    let l = need(&s).await?;
    let locs = blocking(move || l.section_locs(&q.book, &q.section).map(|v| (q.book, v))).await?;
    let (book, locs) = locs;
    let v = s.vault.read().await;
    let mut out = Vec::new();
    for r in v.records.values() {
        for (b, loc) in r.book_links() {
            if b == book && loc.is_some_and(|loc| locs.iter().any(|l| l == loc)) {
                out.push(json!({
                    "id": r.id, "title": r.title, "kind": r.kind, "loc": loc,
                }));
            }
        }
    }
    out.sort_by(|a, b| a["title"].as_str().cmp(&b["title"].as_str()));
    reply(out)
}

#[derive(Deserialize)]
pub(crate) struct OpenReq {
    book: String,
    /// A PDF page number; the first page when absent or not a number.
    loc: Option<String>,
}

/// `POST /api/library/open {book, loc?}`: show the book's PDF in the
/// system's viewer, at the page. It starts a program, so it carries the
/// chat's guard.
pub(crate) async fn open_external(
    State(s): State<AppState>,
    headers: HeaderMap,
    Json(q): Json<OpenReq>,
) -> ApiResult {
    same_machine(&headers)?;
    let l = need(&s).await?;
    let file = l
        .pdf_path(&q.book)
        .map_err(ApiError::bad_request)?
        .ok_or_else(|| ApiError::bad_request("this book is not a PDF"))?;
    if !file.is_file() {
        return Err(ApiError::new(
            StatusCode::NOT_FOUND,
            format!("{} is missing", file.display()),
        ));
    }
    let page: u32 = q
        .loc
        .as_deref()
        .and_then(|l| l.parse().ok())
        .unwrap_or(1)
        .max(1);
    let configured = Settings::load()
        .map_err(|e| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}")))?
        .library
        .viewer;
    let template = configured.or_else(default_viewer).ok_or_else(|| {
        ApiError::bad_request("no PDF viewer found: set [library] viewer in settings.toml")
    })?;
    let argv = viewer_command(&template, &file, page);
    let cwd = file
        .parent()
        .unwrap_or(std::path::Path::new("/"))
        .to_path_buf();
    crate::chat::spawn(&argv, &cwd).map_err(|e| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("{}: {e}", argv[0]),
        )
    })?;
    reply(json!({ "ok": true, "viewer": argv[0], "page": page }))
}

/// The first PDF viewer found, with the way to ask it for a page.
fn default_viewer() -> Option<Vec<String>> {
    const VIEWERS: &[&[&str]] = &[
        &["zathura", "--page={page}", "{file}"],
        &["evince", "--page-index={page}", "{file}"],
        &["okular", "--page", "{page}", "{file}"],
        &["xdg-open", "{file}"],
    ];
    VIEWERS
        .iter()
        .find(|v| crate::chat::which(v[0]).is_some())
        .map(|v| v.iter().map(|a| a.to_string()).collect())
}

/// The viewer's argv: `{file}` and `{page}` replaced. A template without
/// `{file}` gets the file as its last argument.
fn viewer_command(template: &[String], file: &std::path::Path, page: u32) -> Vec<String> {
    let mut argv: Vec<String> = template
        .iter()
        .map(|a| {
            a.replace("{file}", &file.to_string_lossy())
                .replace("{page}", &page.to_string())
        })
        .collect();
    if !template.iter().any(|a| a.contains("{file}")) {
        argv.push(file.to_string_lossy().into_owned());
    }
    argv
}

// ------------------------------------------------------------ jobs
//
// The re-index, started from the Library tab. One at a time (the start-up
// build counts); the UI polls `GET /api/library/job` for the log. It starts
// programs (pdftotext, OCR), so its POST carries the same guard as the chat.

/// A task started from the UI.
#[derive(Clone, serde::Serialize)]
pub struct Job {
    kind: &'static str,
    /// A book id, or "all books".
    scope: String,
    running: bool,
    /// The last [`JOB_LOG`] lines.
    log: Vec<String>,
    /// One line, once done.
    summary: Option<String>,
    failed: bool,
    #[serde(skip)]
    cancel: Arc<AtomicBool>,
}

const JOB_LOG: usize = 400;

type Slot = Arc<std::sync::Mutex<LibrarySlot>>;

fn start_job(s: &AppState, kind: &'static str, scope: String) -> Result<Arc<AtomicBool>, ApiError> {
    let mut slot = s.library.lock().unwrap();
    if slot.building || slot.job.as_ref().is_some_and(|j| j.running) {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "a library task is already running",
        ));
    }
    let cancel = Arc::new(AtomicBool::new(false));
    slot.building = true;
    slot.started = Some(std::time::Instant::now());
    slot.progress = None;
    slot.job = Some(Job {
        kind,
        scope,
        running: true,
        log: vec![],
        summary: None,
        failed: false,
        cancel: cancel.clone(),
    });
    Ok(cancel)
}

/// A log sink writing into the running job.
fn job_log(slot: Slot) -> impl FnMut(&str) + Send {
    move |line: &str| {
        tracing::info!("library: {line}");
        if let Some(j) = slot.lock().unwrap().job.as_mut() {
            j.log.push(line.to_string());
            if j.log.len() > JOB_LOG {
                j.log.drain(..j.log.len() - JOB_LOG);
            }
        }
    }
}

/// A progress sink writing into the slot, for `GET /api/library/job`.
fn progress_sink(slot: Slot) -> impl Fn(&Progress) + Sync {
    move |p: &Progress| slot.lock().unwrap().progress = Some(p.clone())
}

/// Mark the job done; the next request reopens the library.
fn finish_job(slot: &Slot, res: Result<anyhow::Result<String>, tokio::task::JoinError>) {
    let mut slot = slot.lock().unwrap();
    slot.building = false;
    slot.started = None;
    slot.progress = None;
    slot.key = None;
    if let Some(j) = slot.job.as_mut() {
        j.running = false;
        let (summary, failed) = match res {
            Ok(Ok(s)) => (s, false),
            Ok(Err(e)) => (format!("{e:#}"), true),
            Err(e) => (e.to_string(), true),
        };
        j.summary = Some(summary);
        j.failed = failed;
    }
}

/// `GET /api/library/job`: the last task, `null` if none, and what the
/// running build (this task or the one at start-up) is doing, with the
/// seconds since it started.
pub(crate) async fn job(State(s): State<AppState>) -> ApiResult {
    let slot = s.library.lock().unwrap();
    reply(json!({
        "job": slot.job.clone(),
        "building": slot.building,
        "progress": slot.progress,
        "elapsed": slot.started.map(|t| t.elapsed().as_secs()),
    }))
}

/// `POST /api/library/job/cancel`: running calls finish, no new one starts.
pub(crate) async fn cancel_job(State(s): State<AppState>, headers: HeaderMap) -> ApiResult {
    same_machine(&headers)?;
    let mut slot = s.library.lock().unwrap();
    match slot.job.as_mut() {
        Some(j) if j.running => {
            j.cancel.store(true, Ordering::SeqCst);
            j.log
                .push("stopping: the running calls finish first…".into());
            reply(json!({ "ok": true }))
        }
        _ => Err(ApiError::new(StatusCode::CONFLICT, "nothing is running")),
    }
}

#[derive(Deserialize)]
pub(crate) struct IndexReq {
    /// Extract every book again (minutes), not only what changed.
    #[serde(default)]
    force: bool,
}

/// `POST /api/library/index {force?}`: re-index, as a job.
pub(crate) async fn start_index(
    State(s): State<AppState>,
    headers: HeaderMap,
    Json(q): Json<IndexReq>,
) -> ApiResult {
    same_machine(&headers)?;
    let file = need(&s).await?.manifest.file.clone();
    let cancel = start_job(&s, "index", "all books".into())?;
    let slot = s.library.clone();
    tokio::spawn(async move {
        let mut log = job_log(slot.clone());
        let progress_slot = slot.clone();
        let res = tokio::task::spawn_blocking(move || {
            let mut lib = Library::open(&file)?;
            let sink = progress_sink(progress_slot);
            lib.build_with(q.force, &mut log, &Watch::new(&sink, Some(&cancel)))?;
            let stats = lib.stats();
            let units: usize = stats.values().map(|s| s.units).sum();
            let unreadable: usize = stats.values().map(|s| s.unreadable).sum();
            let errors = stats.values().filter(|s| s.error.is_some()).count();
            Ok(format!(
                "{} books, {units} pages, {unreadable} unreadable{}",
                stats.len(),
                if errors > 0 {
                    format!(", {errors} with errors")
                } else {
                    String::new()
                }
            ))
        })
        .await;
        finish_job(&slot, res);
    });
    reply(json!({ "ok": true }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn viewer_templates() {
        let f = std::path::Path::new("/b/x.pdf");
        let t = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            viewer_command(&t(&["zathura", "--page={page}", "{file}"]), f, 42),
            ["zathura", "--page=42", "/b/x.pdf"]
        );
        assert_eq!(
            viewer_command(&t(&["okular", "--page", "{page}"]), f, 3),
            ["okular", "--page", "3", "/b/x.pdf"]
        );
    }
}
