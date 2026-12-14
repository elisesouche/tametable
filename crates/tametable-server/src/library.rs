//! The game's books, through the vault's `library = "…/library.toml"`.
//!
//! The library is opened lazily and reopened when the vault's config points
//! elsewhere or the manifest changes. On start and on vault switch, a
//! background build re-indexes the books that changed (fast when nothing
//! did). Search and reading never need pdftotext nor the LLM.

use super::{ApiError, ApiResult, AppState, reply};
use crate::chat::same_machine;
use axum::{
    Json,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use serde_json::json;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::SystemTime;
use tametable_core::Issue;
use tametable_core::Settings;
use tametable_library::enrich::Options;
use tametable_library::{Format, Library, index::Filters};
use tower::ServiceExt;
use tower_http::services::ServeFile;

#[derive(Default)]
pub struct LibrarySlot {
    /// The manifest the library was opened from, and its mtime then.
    key: Option<(PathBuf, Option<SystemTime>)>,
    lib: Option<Arc<Library>>,
    error: Option<String>,
    building: bool,
    /// The last task started from the UI (index, enrich), running or done.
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
        }
        let res = tokio::task::spawn_blocking(move || {
            let mut lib = Library::open(&file)?;
            lib.build(false, &mut |l| tracing::info!("library: {l}"))
        })
        .await;
        let mut slot = s.library.lock().unwrap();
        slot.building = false;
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
pub(crate) struct BookQuery {
    book: String,
}

/// `GET /api/library/toc?book=`: the table of contents and section summaries.
pub(crate) async fn toc(State(s): State<AppState>, Query(q): Query<BookQuery>) -> ApiResult {
    let l = need(&s).await?;
    let out = blocking(move || {
        l.book(&q.book)?;
        Ok(json!({ "toc": l.toc(&q.book), "sections": l.sections(&q.book) }))
    })
    .await?;
    reply(out)
}

#[derive(Deserialize)]
pub(crate) struct SearchQuery {
    q: String,
    book: Option<String>,
    kind: Option<String>,
    doctype: Option<String>,
    limit: Option<usize>,
}

/// `GET /api/library/search?q=&book=&kind=&doctype=&limit=`.
pub(crate) async fn search(State(s): State<AppState>, Query(q): Query<SearchQuery>) -> ApiResult {
    let l = need(&s).await?;
    let hits = blocking(move || {
        let f = Filters {
            book: q.book.as_deref(),
            kind: q.kind.as_deref(),
            doctype: q.doctype.as_deref(),
        };
        l.search(&q.q, &f, q.limit.unwrap_or(30).min(200))
    })
    .await?;
    reply(hits)
}

#[derive(Deserialize)]
pub(crate) struct UnitsQuery {
    book: String,
    /// First locator; the book's start when absent.
    loc: Option<String>,
    count: Option<usize>,
}

/// `GET /api/library/units?book=&loc=&count=`: unit texts (repairs applied).
pub(crate) async fn units(State(s): State<AppState>, Query(q): Query<UnitsQuery>) -> ApiResult {
    let l = need(&s).await?;
    let out = blocking(move || {
        let count = q.count.unwrap_or(1).clamp(1, 5000);
        match &q.loc {
            Some(loc) => l.read(&q.book, loc, count),
            None => Ok(l.units(&q.book)?.into_iter().take(count).collect()),
        }
    })
    .await?;
    reply(out)
}

#[derive(Deserialize)]
pub(crate) struct NameQuery {
    name: Option<String>,
}

/// `GET /api/library/entity?name=`: glossary entries; all of them without a
/// name.
pub(crate) async fn entity(State(s): State<AppState>, Query(q): Query<NameQuery>) -> ApiResult {
    let l = need(&s).await?;
    let out = blocking(move || {
        Ok(
            match q.name.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
                Some(n) => l.entity(n),
                None => l.glossary(),
            },
        )
    })
    .await?;
    reply(out)
}

/// `GET /books/{id}`: the book's PDF, with Range support (pdf.js streams
/// it). `GET /books/{id}/{loc}` gives a page scan of an image book. Only
/// files the manifest lists are served.
pub(crate) async fn file(
    State(s): State<AppState>,
    Path(path): Path<String>,
    req: axum::extract::Request,
) -> Response {
    let Ok(l) = need(&s).await else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let (id, loc) = match path.split_once('/') {
        Some((id, loc)) => (id, Some(loc)),
        None => (path.as_str(), None),
    };
    let Some(b) = l.manifest.book(id) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let format = b.format(l.manifest.root());
    let file = match (format, loc) {
        (Format::Pdf, None) => l.manifest.source(b),
        (Format::Images, Some(loc)) => {
            let tmp = std::env::temp_dir();
            match tametable_library::units::render(&l.manifest, b, loc, &tmp) {
                Ok(Some(p)) => p,
                _ => return StatusCode::NOT_FOUND.into_response(),
            }
        }
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    match ServeFile::new(file).oneshot(req).await {
        Ok(r) => r.into_response(),
        Err(e) => match e {},
    }
}

// ------------------------------------------------------------ jobs
//
// Long tasks started from the Library tab: re-index, and the LLM stages
// (`library enrich`). One at a time (the start-up build counts); the UI
// polls `GET /api/library/job` for the log. They start programs (pdftotext,
// claude), so their POSTs carry the same guard as the chat.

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

/// Mark the job done; the next request reopens the library.
fn finish_job(slot: &Slot, res: Result<anyhow::Result<String>, tokio::task::JoinError>) {
    let mut slot = slot.lock().unwrap();
    slot.building = false;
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

/// `GET /api/library/job`: the last task, `null` if none.
pub(crate) async fn job(State(s): State<AppState>) -> ApiResult {
    reply(json!({ "job": s.library.lock().unwrap().job.clone() }))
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
    start_job(&s, "index", "all books".into())?;
    let slot = s.library.clone();
    tokio::spawn(async move {
        let mut log = job_log(slot.clone());
        let res = tokio::task::spawn_blocking(move || {
            let mut lib = Library::open(&file)?;
            lib.build(q.force, &mut log)?;
            let stats = lib.stats();
            let units: usize = stats.values().map(|s| s.units).sum();
            let unrepaired: usize = stats.values().map(|s| s.unrepaired).sum();
            let errors = stats.values().filter(|s| s.error.is_some()).count();
            Ok(format!(
                "{} books, {units} pages, {unrepaired} to repair{}",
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

#[derive(Deserialize)]
pub(crate) struct EnrichReq {
    /// One book; all of them when absent.
    book: Option<String>,
    /// `repair`, `toc` or `sections`; all three when absent.
    stage: Option<String>,
    #[serde(default)]
    dry_run: bool,
    #[serde(default)]
    force: bool,
    budget_usd: Option<f64>,
}

/// `POST /api/library/enrich`: a dry run answers at once
/// (`{report, log}`); a real run starts a job.
pub(crate) async fn start_enrich(
    State(s): State<AppState>,
    headers: HeaderMap,
    Json(q): Json<EnrichReq>,
) -> ApiResult {
    same_machine(&headers)?;
    let l = need(&s).await?;
    let llm = Settings::load()
        .map_err(|e| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}")))?
        .llm;
    let mut o = Options {
        books: q.book.iter().cloned().collect(),
        force: q.force,
        dry_run: q.dry_run,
        budget_usd: q.budget_usd,
        ..Options::default()
    };
    match q.stage.as_deref() {
        None | Some("all") => {}
        Some("repair") => o.repair = true,
        Some("toc") => o.toc = true,
        Some("sections") => o.sections = true,
        Some(x) => return Err(ApiError::bad_request(format!("unknown stage {x}"))),
    }
    if q.dry_run {
        let (report, log) = blocking(move || {
            let mut lines = Vec::new();
            // the per-call lines are too many to show
            let r = l.enrich(&llm, &o, &mut |x: &str| {
                if !x.starts_with("  ") {
                    lines.push(x.to_string());
                }
            })?;
            Ok((r, lines))
        })
        .await?;
        return reply(json!({ "report": report, "log": log }));
    }
    let file = l.manifest.file.clone();
    drop(l);
    o.cancel = start_job(
        &s,
        "enrich",
        q.book.clone().unwrap_or_else(|| "all books".into()),
    )?;
    let slot = s.library.clone();
    tokio::spawn(async move {
        let mut log = job_log(slot.clone());
        let res = tokio::task::spawn_blocking(move || {
            let mut lib = Library::open(&file)?;
            let r = lib.enrich(&llm, &o, &mut log)?;
            if r.done + r.written > 0 {
                lib.build(false, &mut log)?;
            }
            Ok(format!(
                "{} done, {} failed, {} kept (edited by hand), {} written without the LLM; reported cost ${:.2}{}",
                r.done,
                r.failed,
                r.kept,
                r.written,
                r.cost_usd,
                if r.cancelled {
                    " (stopped)"
                } else if r.stopped_by_budget {
                    " (budget reached)"
                } else {
                    ""
                }
            ))
        })
        .await;
        finish_job(&slot, res);
    });
    reply(json!({ "ok": true }))
}
