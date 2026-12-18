//! HTTP + WebSocket server over a vault. Binds to localhost only.

mod chat;
pub mod geocode;
pub mod library;

use axum::{
    Json, Router,
    body::Bytes,
    extract::{Query, State, WebSocketUpgrade, ws::Message},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
};
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use tametable_core::config::is_vault;
use tametable_core::vault::{Record, is_temp_file, trash_dir};
use tametable_core::{Config, Recents, Vault, VaultError};
use tokio::sync::{RwLock, broadcast};
use tower::ServiceExt;
use tower_http::services::{ServeDir, ServeFile};

#[derive(Clone)]
pub struct AppState {
    pub vault: Arc<RwLock<Vault>>,
    pub events: broadcast::Sender<String>,
    pub recents: Arc<std::sync::Mutex<Recents>>,
    /// The vault's library (books), opened lazily.
    pub library: Arc<std::sync::Mutex<library::LibrarySlot>>,
    /// Keeps the current vault's file watcher alive; replaced on a switch.
    watcher: Arc<std::sync::Mutex<Option<Box<dyn std::any::Any + Send>>>>,
}

pub struct ServeOptions {
    pub addr: SocketAddr,
    /// Built frontend (`web/dist`); not served when missing.
    pub web_dir: Option<PathBuf>,
    /// Where the recent-vaults list lives; `None` keeps it in memory only.
    pub recents_file: Option<PathBuf>,
}

struct ApiError(StatusCode, Value);

impl ApiError {
    fn new(status: StatusCode, msg: impl std::fmt::Display) -> Self {
        ApiError(status, json!({ "error": msg.to_string() }))
    }

    fn bad_request(msg: impl std::fmt::Display) -> Self {
        Self::new(StatusCode::BAD_REQUEST, msg)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(self.1)).into_response()
    }
}

impl From<VaultError> for ApiError {
    fn from(e: VaultError) -> Self {
        let status = match &e {
            VaultError::NotFound(_) => StatusCode::NOT_FOUND,
            VaultError::Exists(_) => StatusCode::CONFLICT,
            VaultError::UnknownKind(_) | VaultError::InvalidId(_) => StatusCode::BAD_REQUEST,
            VaultError::Io(_) => StatusCode::INTERNAL_SERVER_ERROR,
            VaultError::Conflict { current, hash } => {
                return ApiError(
                    StatusCode::CONFLICT,
                    json!({"error": e.to_string(), "conflict": true, "text": current, "hash": hash}),
                );
            }
        };
        Self::new(status, e)
    }
}

type ApiResult = Result<Response, ApiError>;

/// A JSON reply, serialized right away: `body` may borrow from the vault,
/// whose lock the handler still holds.
fn reply(body: impl Serialize) -> ApiResult {
    Ok(Json(body).into_response())
}

/// Run an API mutation under the write lock, then announce what it changed.
async fn mutate<T>(
    s: &AppState,
    f: impl FnOnce(&mut Vault) -> Result<T, VaultError>,
) -> Result<T, ApiError> {
    let mut v = s.vault.write().await;
    let before = hashes(&v);
    let out = f(&mut v)?;
    announce(s, &before, &v, None);
    Ok(out)
}

/// Light entry for the finder and the record browser.
#[derive(Serialize)]
struct Summary<'a> {
    id: &'a str,
    kind: &'a str,
    title: &'a str,
    aliases: &'a [String],
    tags: &'a [String],
    parent: Option<&'a str>,
    path: &'a str,
    hash: &'a str,
}

fn summary(r: &Record) -> Summary<'_> {
    Summary {
        id: &r.id,
        kind: &r.kind,
        title: &r.title,
        aliases: &r.aliases,
        tags: &r.tags,
        parent: r.parent.as_deref(),
        path: &r.path,
        hash: &r.hash,
    }
}

/// Id, title and kind of a record: what the map lists as related.
#[derive(Serialize)]
struct Brief<'a> {
    id: &'a str,
    title: &'a str,
    kind: &'a str,
}

#[derive(Deserialize)]
struct IdQuery {
    id: String,
}

async fn list_records(State(s): State<AppState>) -> ApiResult {
    let v = s.vault.read().await;
    reply(v.records.values().map(summary).collect::<Vec<_>>())
}

async fn get_config(State(s): State<AppState>) -> ApiResult {
    reply(&s.vault.read().await.config)
}

async fn get_record(State(s): State<AppState>, Query(q): Query<IdQuery>) -> ApiResult {
    let v = s.vault.read().await;
    let r = v.get(&q.id)?;
    let text = v.read(&q.id)?;
    reply(json!({ "record": r, "text": text }))
}

#[derive(Deserialize)]
struct PutBody {
    text: String,
    base_hash: Option<String>,
}

/// Editor saves. Not announced: the saving editor would race its own write.
async fn put_record(
    State(s): State<AppState>,
    Query(q): Query<IdQuery>,
    Json(b): Json<PutBody>,
) -> ApiResult {
    let mut v = s.vault.write().await;
    let hash = v.write(&q.id, &b.text, b.base_hash.as_deref())?;
    reply(json!({ "hash": hash, "record": v.get(&q.id)? }))
}

#[derive(Deserialize)]
struct CreateBody {
    kind: Option<String>,
    parent: Option<String>,
    title: String,
    #[serde(default)]
    body: String,
}

async fn create_record(State(s): State<AppState>, Json(b): Json<CreateBody>) -> ApiResult {
    let id = match (b.parent.as_deref(), b.kind.as_deref()) {
        (Some(p), _) => mutate(&s, |v| v.create_child(p, &b.title, &b.body)).await?,
        (None, Some(k)) => mutate(&s, |v| v.create(k, &b.title, &b.body)).await?,
        (None, None) => return Err(ApiError::bad_request("kind or parent required")),
    };
    reply(json!({ "id": id }))
}

async fn delete_record(State(s): State<AppState>, Query(q): Query<IdQuery>) -> ApiResult {
    mutate(&s, |v| v.delete(&q.id)).await?;
    reply(json!({ "ok": true }))
}

#[derive(Deserialize)]
struct RenameBody {
    id: String,
    new_id: String,
}

async fn rename_record(State(s): State<AppState>, Json(b): Json<RenameBody>) -> ApiResult {
    let mut v = s.vault.write().await;
    let before = hashes(&v);
    let (new_id, n) = v.rename(&b.id, &b.new_id)?;
    announce(&s, &before, &v, Some((&b.id, &new_id)));
    reply(json!({ "rewrites": n, "id": new_id }))
}

#[derive(Deserialize)]
struct MoveBody {
    id: String,
    kind: String,
}

async fn move_record(State(s): State<AppState>, Json(b): Json<MoveBody>) -> ApiResult {
    mutate(&s, |v| v.move_kind(&b.id, &b.kind)).await?;
    reply(json!({ "ok": true }))
}

#[derive(Deserialize)]
struct FieldBody {
    id: String,
    key: String,
    value: Option<Value>,
}

async fn set_field(State(s): State<AppState>, Json(b): Json<FieldBody>) -> ApiResult {
    let value = b.value.filter(|x| !x.is_null());
    let hash = mutate(&s, |v| v.set_field(&b.id, &b.key, value.as_ref())).await?;
    reply(json!({ "hash": hash }))
}

#[derive(Deserialize)]
struct AttachQuery {
    id: String,
    name: String,
}

async fn attach(State(s): State<AppState>, Query(q): Query<AttachQuery>, body: Bytes) -> ApiResult {
    let path = s.vault.write().await.attach(&q.id, &q.name, &body)?;
    reply(json!({ "path": path }))
}

async fn backlinks(State(s): State<AppState>, Query(q): Query<IdQuery>) -> ApiResult {
    let v = s.vault.read().await;
    v.get(&q.id)?;
    reply(
        v.backlinks(&q.id)
            .into_iter()
            .map(summary)
            .collect::<Vec<_>>(),
    )
}

async fn mentions(State(s): State<AppState>, Query(q): Query<IdQuery>) -> ApiResult {
    reply(s.vault.read().await.unlinked_mentions(&q.id)?)
}

#[derive(Deserialize)]
struct LinkMentionBody {
    from: String,
    target: String,
    start: usize,
    end: usize,
}

async fn link_mention(State(s): State<AppState>, Json(b): Json<LinkMentionBody>) -> ApiResult {
    let hash = mutate(&s, |v| v.link_mention(&b.from, &b.target, b.start, b.end)).await?;
    reply(json!({ "hash": hash }))
}

#[derive(Deserialize)]
struct SearchQuery {
    q: String,
    limit: Option<usize>,
}

/// Full-text search over the records (the UI joins hits to its summaries).
async fn search_records(State(s): State<AppState>, Query(q): Query<SearchQuery>) -> ApiResult {
    let v = s.vault.read().await;
    reply(v.search(&q.q, q.limit.unwrap_or(40).min(200)))
}

async fn scene_graph(State(s): State<AppState>) -> ApiResult {
    reply(s.vault.read().await.scene_graph())
}

async fn link_graph(State(s): State<AppState>) -> ApiResult {
    reply(json!({ "edges": s.vault.read().await.link_graph() }))
}

async fn issues(State(s): State<AppState>) -> ApiResult {
    let mut all = s.vault.read().await.issues.clone();
    all.extend(library::book_ref_issues(&s).await);
    reply(&all)
}

/// Records with `geo: [lat, lon]` (places, and any other kind given a
/// location) as GeoJSON, with the records referring to them.
async fn places(State(s): State<AppState>) -> ApiResult {
    let v = s.vault.read().await;
    let features: Vec<Value> = v
        .records
        .values()
        .filter_map(|r| {
            let geo = r.fields.get("geo")?.as_array()?;
            let lat = geo.first()?.as_f64()?;
            let lon = geo.get(1)?.as_f64()?;
            let related: Vec<Brief> = v
                .backlinks(&r.id)
                .into_iter()
                .map(|b| Brief {
                    id: &b.id,
                    title: &b.title,
                    kind: &b.kind,
                })
                .collect();
            Some(json!({
                "type": "Feature",
                "geometry": {"type": "Point", "coordinates": [lon, lat]},
                "properties": {
                    "id": r.id, "title": r.title, "kind": r.kind,
                    "address": r.fields.get("address"),
                    "related": related,
                }
            }))
        })
        .collect();
    reply(json!({ "type": "FeatureCollection", "features": features }))
}

#[derive(Deserialize)]
struct GeocodeQuery {
    q: String,
    limit: Option<usize>,
}

/// Address search (OpenStreetMap Nominatim): `{results: [{label, lat, lon, kind}]}`.
async fn geocode_search(Query(q): Query<GeocodeQuery>) -> ApiResult {
    let limit = q.limit.unwrap_or(6).clamp(1, 10);
    let results = geocode::search(q.q, limit)
        .await
        .map_err(|e| ApiError::new(StatusCode::BAD_GATEWAY, e))?;
    reply(json!({ "results": results }))
}

async fn ws(State(s): State<AppState>, up: WebSocketUpgrade) -> Response {
    up.on_upgrade(move |socket| async move {
        let (mut tx, mut rx) = socket.split();
        let mut events = s.events.subscribe();
        let send = tokio::spawn(async move {
            while let Ok(msg) = events.recv().await {
                if tx.send(Message::Text(msg.into())).await.is_err() {
                    break;
                }
            }
        });
        while let Some(Ok(msg)) = rx.next().await {
            if let Message::Text(t) = msg
                && let Ok(v) = serde_json::from_str::<Value>(&t)
                && v.get("type").and_then(|x| x.as_str()) == Some("focus")
            {
                let _ = s.events.send(t.to_string());
            }
        }
        send.abort();
    })
}

pub fn router(state: AppState, web_dir: Option<PathBuf>) -> Router {
    let api = Router::new()
        .route("/config", get(get_config))
        .route("/records", get(list_records))
        .route(
            "/record",
            get(get_record)
                .put(put_record)
                .post(create_record)
                .delete(delete_record),
        )
        .route("/record/rename", post(rename_record))
        .route("/record/move", post(move_record))
        .route("/record/field", post(set_field))
        .route("/record/attach", post(attach))
        .route("/record/link-mention", post(link_mention))
        .route("/backlinks", get(backlinks))
        .route("/mentions", get(mentions))
        .route("/search", get(search_records))
        .route("/graph/scenes", get(scene_graph))
        .route("/graph/links", get(link_graph))
        .route("/places", get(places))
        .route("/geocode", get(geocode_search))
        .route("/issues", get(issues))
        .route("/vaults", get(list_vaults))
        .route("/vault/open", post(open_vault))
        .route("/library", get(library::overview))
        .route("/library/search", get(library::search))
        .route("/library/docs", get(library::docs))
        .route("/library/doc", get(library::doc))
        .route("/library/citations", get(library::citations))
        .route("/library/open", post(library::open_external))
        .route("/library/job", get(library::job))
        .route("/library/job/cancel", post(library::cancel_job))
        .route("/library/index", post(library::start_index))
        .route("/chat", post(chat::chat));
    let mut app = Router::new()
        .nest("/api", api)
        .route("/ws", get(ws))
        .route("/files/{*path}", get(files))
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            require_vault,
        ))
        .layer(axum::extract::DefaultBodyLimit::max(64 * 1024 * 1024));
    if let Some(dir) = web_dir.filter(|d| d.join("index.html").exists()) {
        let index = dir.join("index.html");
        app = app.fallback_service(ServeDir::new(dir).fallback(ServeFile::new(index)));
    } else {
        #[cfg(feature = "embed-ui")]
        {
            app = app.fallback(embedded::serve);
        }
    }
    app.with_state(state)
}

/// With no vault open (`Vault::empty`), only what lets the UI open one is served:
/// everything else is a 409 `{"no_vault": true}`. Without this, paths would
/// resolve against the empty root, i.e. the working directory.
async fn require_vault(
    State(s): State<AppState>,
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    let path = req.uri().path();
    let open = matches!(
        path,
        "/ws" | "/api/vaults" | "/api/vault/open" | "/api/geocode"
    ) || !(path.starts_with("/api/")
        || path.starts_with("/files/")
        || path.starts_with("/books/"));
    if open || !s.vault.read().await.is_placeholder() {
        return next.run(req).await;
    }
    ApiError(
        StatusCode::CONFLICT,
        json!({"error": "no vault is open", "no_vault": true}),
    )
    .into_response()
}

/// The UI baked into the binary (`embed-ui`), with the same SPA fallback as
/// `ServeDir`: unknown paths get `index.html`.
#[cfg(feature = "embed-ui")]
mod embedded {
    use axum::{
        http::{Uri, header},
        response::{IntoResponse, Response},
    };

    #[derive(rust_embed::RustEmbed)]
    #[folder = "$CARGO_MANIFEST_DIR/../../web/dist"]
    struct Dist;

    pub async fn serve(uri: Uri) -> Response {
        let path = uri.path().trim_start_matches('/');
        let (path, file) = match Dist::get(path) {
            Some(f) if !path.is_empty() => (path, f),
            _ => ("index.html", Dist::get("index.html").expect("index.html")),
        };
        let mime = mime_guess::from_path(path).first_or_octet_stream();
        ([(header::CONTENT_TYPE, mime.to_string())], file.data).into_response()
    }
}

/// Snapshot of `id -> hash`, to diff the vault after a reload.
fn hashes(v: &Vault) -> HashMap<String, String> {
    v.records
        .iter()
        .map(|(k, r)| (k.clone(), r.hash.clone()))
        .collect()
}

/// The `changed` WebSocket message: records whose hash differs from `before`,
/// and records that disappeared. `renamed` (old id, new id) lets clients
/// showing the old id follow it.
fn change_message(
    before: &HashMap<String, String>,
    v: &Vault,
    renamed: Option<(&str, &str)>,
) -> Value {
    let after = hashes(v);
    let changed: Vec<&String> = after
        .iter()
        .filter(|(k, h)| before.get(*k) != Some(*h))
        .map(|(k, _)| k)
        .collect();
    let deleted: Vec<&String> = before.keys().filter(|k| !after.contains_key(*k)).collect();
    let mut msg = json!({"type": "changed", "changed": changed, "deleted": deleted});
    if let Some((from, to)) = renamed {
        let mut m = serde_json::Map::new();
        m.insert(from.to_string(), Value::from(to));
        msg["renamed"] = Value::Object(m);
    }
    msg
}

/// Tell clients what an API mutation changed. The mutation reloads the vault
/// itself, so the watcher event that follows finds no difference: without this,
/// an open editor would never reload a record the API wrote (geo, renames…).
fn announce(
    s: &AppState,
    before: &HashMap<String, String>,
    v: &Vault,
    renamed: Option<(&str, &str)>,
) {
    let _ = s
        .events
        .send(change_message(before, v, renamed).to_string());
}

/// Watch the vault folder; on change, reload and broadcast what changed.
fn spawn_watcher(state: AppState, root: PathBuf) -> anyhow::Result<Box<dyn std::any::Any + Send>> {
    use notify_debouncer_full::{new_debouncer, notify::RecursiveMode};
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let mut debouncer = new_debouncer(std::time::Duration::from_millis(150), None, move |res| {
        if let Ok(events) = res {
            let _ = tx.send(events);
        }
    })?;
    debouncer.watch(&root, RecursiveMode::Recursive)?;
    let trash = trash_dir(&root);
    tokio::spawn(async move {
        while let Some(events) = rx.recv().await {
            let events: Vec<notify_debouncer_full::DebouncedEvent> = events;
            let relevant = events.iter().any(|e| {
                e.paths
                    .iter()
                    .any(|p| !p.starts_with(&trash) && !is_temp_file(p))
            });
            if !relevant {
                continue;
            }
            let mut v = state.vault.write().await;
            let before = hashes(&v);
            if v.reload().is_err() {
                continue;
            }
            let msg = change_message(&before, &v, None);
            drop(v);
            let _ = state.events.send(msg.to_string());
        }
    });
    // Dropping the debouncer closes the channel, which ends the task above.
    Ok(Box::new(debouncer))
}

/// Raw vault files, resolved against the *current* vault root.
async fn files(
    State(s): State<AppState>,
    axum::extract::Path(path): axum::extract::Path<String>,
) -> Response {
    let root = s.vault.read().await.root.clone();
    let req = axum::http::Request::builder()
        .uri(format!("/{path}"))
        .body(axum::body::Body::empty())
        .expect("valid request");
    match ServeDir::new(root).oneshot(req).await {
        Ok(r) => r.into_response(),
        Err(e) => match e {},
    }
}

fn vault_name(p: &std::path::Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| p.display().to_string())
}

async fn list_vaults(State(s): State<AppState>) -> Json<Value> {
    let current = s.vault.read().await.root.clone();
    let recent: Vec<Value> = s
        .recents
        .lock()
        .unwrap()
        .vaults
        .iter()
        .map(|p| json!({"path": p, "name": vault_name(p), "valid": is_vault(p)}))
        .collect();
    Json(json!({"current": current, "recent": recent}))
}

#[derive(Deserialize)]
struct OpenBody {
    path: String,
    /// Create the vault if the folder is missing or empty.
    #[serde(default)]
    create: bool,
    game: Option<String>,
}

fn expand_home(p: &str) -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    match (p, home) {
        ("~", Some(h)) => h,
        (p, Some(h)) if p.starts_with("~/") => h.join(&p[2..]),
        (p, _) => PathBuf::from(p),
    }
}

async fn open_vault(State(s): State<AppState>, Json(b): Json<OpenBody>) -> ApiResult {
    if b.path.trim().is_empty() {
        return Err(ApiError::bad_request("empty path"));
    }
    let path = expand_home(b.path.trim());
    if !is_vault(&path) {
        let empty = !path.exists()
            || path
                .read_dir()
                .map(|mut d| d.next().is_none())
                .unwrap_or(false);
        if !b.create {
            return Err(ApiError::bad_request(format!(
                "{} is not a vault (no .tametable/config.toml)",
                path.display()
            )));
        }
        if !empty {
            return Err(ApiError::bad_request(format!(
                "{} is not empty and not a vault",
                path.display()
            )));
        }
        let config = Config {
            game: b.game.unwrap_or_else(|| "generic".into()),
            ..Config::default()
        };
        Vault::init(&path, &config).map_err(ApiError::bad_request)?;
    }
    let vault = Vault::open(&path).map_err(ApiError::bad_request)?;
    let root = vault.root.clone();
    let watcher = spawn_watcher(s.clone(), root.clone()).map_err(ApiError::bad_request)?;
    *s.vault.write().await = vault;
    // Replacing the old watcher drops it, which stops its task.
    *s.watcher.lock().unwrap() = Some(watcher);
    s.recents.lock().unwrap().touch(&root);
    let _ = s.events.send(json!({"type": "vault"}).to_string());
    library::spawn_build(s.clone());
    reply(json!({ "path": root }))
}

pub async fn serve(vault: Option<Vault>, opts: ServeOptions) -> anyhow::Result<()> {
    let listener = tokio::net::TcpListener::bind(opts.addr).await?;
    serve_on(listener, vault, opts).await
}

/// Like `serve`, on a listener the caller already bound (`opts.addr` is
/// ignored). The desktop app uses it to learn the port before starting.
pub async fn serve_on(
    listener: tokio::net::TcpListener,
    vault: Option<Vault>,
    opts: ServeOptions,
) -> anyhow::Result<()> {
    let (events, _) = broadcast::channel(256);
    let mut recents = Recents::load(opts.recents_file);
    let vault = vault.unwrap_or_else(Vault::empty);
    let root = (!vault.is_placeholder()).then(|| vault.root.clone());
    if let Some(root) = &root {
        recents.touch(root);
    }
    let state = AppState {
        vault: Arc::new(RwLock::new(vault)),
        events,
        recents: Arc::new(std::sync::Mutex::new(recents)),
        library: Default::default(),
        watcher: Arc::new(std::sync::Mutex::new(None)),
    };
    if let Some(root) = root {
        let watcher = spawn_watcher(state.clone(), root)?;
        *state.watcher.lock().unwrap() = Some(watcher);
    }
    library::spawn_build(state.clone());
    let app = router(state, opts.web_dir);
    println!("Tametable on http://{}", listener.local_addr()?);
    axum::serve(listener, app).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use tametable_library::Library;
    use tower::ServiceExt;

    fn state(vault: Vault) -> AppState {
        AppState {
            vault: Arc::new(RwLock::new(vault)),
            events: broadcast::channel(8).0,
            recents: Arc::new(std::sync::Mutex::new(Recents::load(None))),
            library: Default::default(),
            watcher: Arc::new(std::sync::Mutex::new(None)),
        }
    }

    async fn status(app: &Router, method: &str, uri: &str) -> StatusCode {
        let req = Request::builder()
            .method(method)
            .uri(uri)
            .body(Body::empty())
            .unwrap();
        app.clone().oneshot(req).await.unwrap().status()
    }

    /// With no vault open, only the endpoints that open one answer; nothing
    /// may resolve against the (empty) root, i.e. the working directory.
    #[tokio::test]
    async fn no_vault_only_serves_the_vault_switcher() {
        let app = router(state(Vault::empty()), None);
        assert_eq!(status(&app, "GET", "/api/vaults").await, StatusCode::OK);
        for (m, uri) in [
            ("GET", "/api/records"),
            ("GET", "/api/config"),
            ("POST", "/api/record?id=x"),
            ("DELETE", "/api/record?id=x"),
            ("GET", "/files/Cargo.toml"),
        ] {
            assert_eq!(
                status(&app, m, uri).await,
                StatusCode::CONFLICT,
                "{m} {uri}"
            );
        }
    }

    #[tokio::test]
    async fn a_real_vault_is_served_normally() {
        let dir = std::env::temp_dir().join(format!("tt-novault-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Vault::init(&dir, &Config::default()).unwrap();
        let app = router(state(Vault::open(&dir).unwrap()), None);
        assert_eq!(status(&app, "GET", "/api/records").await, StatusCode::OK);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    async fn get_json(app: &Router, uri: &str) -> (StatusCode, Value) {
        use http_body_util::BodyExt;
        let req = Request::builder().uri(uri).body(Body::empty()).unwrap();
        let res = app.clone().oneshot(req).await.unwrap();
        let status = res.status();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    /// Launching a chat spawns programs: only JSON, only from a loopback page.
    #[tokio::test]
    async fn chat_is_guarded() {
        let dir = tempfile::tempdir().unwrap();
        let vault = dir.path().join("vault");
        Vault::init(&vault, &Config::default()).unwrap();
        let app = router(state(Vault::open(&vault).unwrap()), None);
        let post = |origin: &str, ctype: &str| {
            Request::builder()
                .method("POST")
                .uri("/api/chat")
                .header("origin", origin)
                .header("content-type", ctype)
                .body(Body::from("{}"))
                .unwrap()
        };
        let st = |r: Request<Body>| {
            let app = app.clone();
            async move { app.oneshot(r).await.unwrap().status() }
        };
        assert_eq!(
            st(post("https://evil.com", "application/json")).await,
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            st(post("http://127.0.0.1:7700", "text/plain")).await,
            StatusCode::UNSUPPORTED_MEDIA_TYPE
        );
    }

    #[tokio::test]
    async fn library_routes() {
        let dir = tempfile::tempdir().unwrap();
        let vault = dir.path().join("vault");
        Vault::init(&vault, &Config::default()).unwrap();

        // No library: the overview says so, books are not found.
        let app = router(state(Vault::open(&vault).unwrap()), None);
        let (st, v) = get_json(&app, "/api/library").await;
        assert_eq!(st, StatusCode::OK);
        assert!(v["library"].is_null());
        assert_eq!(
            status(&app, "GET", "/api/library/docs").await,
            StatusCode::NOT_FOUND
        );

        // A library with one text book, and a record citing it.
        std::fs::write(dir.path().join("notes.md"), "# Effet RK\nLa Traque.\n").unwrap();
        std::fs::write(
            dir.path().join("library.toml"),
            "[[book]]\nid = \"notes\"\ntitle = \"Notes\"\npath = \"notes.md\"\n",
        )
        .unwrap();
        let cfg = Config::path(&vault);
        let text = std::fs::read_to_string(&cfg).unwrap();
        std::fs::write(&cfg, format!("library = \"../library.toml\"\n{text}")).unwrap();
        std::fs::write(
            vault.join("notes/cite.md"),
            "---\ntitle: Cite\n---\n[[book:notes#effet-rk]] [[book:nope#3]]\n",
        )
        .unwrap();
        let app = router(state(Vault::open(&vault).unwrap()), None);
        let (_, v) = get_json(&app, "/api/library").await;
        assert_eq!(v["library"]["books"][0]["id"], "notes");
        assert_eq!(v["library"]["indexed"], false);
        // The books' files are never served: PDFs open in an external viewer.
        assert_eq!(
            status(&app, "GET", "/books/notes").await,
            StatusCode::NOT_FOUND
        );
        let (_, issues) = get_json(&app, "/api/issues").await;
        let bad: Vec<&Value> = issues
            .as_array()
            .unwrap()
            .iter()
            .filter(|i| i["type"] == "bad-book-ref")
            .collect();
        assert!(
            bad.iter()
                .any(|i| i["from"] == "cite" && i["target"] == "book:nope#3"),
            "{issues}"
        );
        // Not indexed yet: search says so instead of failing silently, and
        // there are no sections to list.
        let (st, _) = get_json(&app, "/api/library/search?q=traque").await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
        let (st, v) = get_json(&app, "/api/library/docs").await;
        assert_eq!((st, v), (StatusCode::OK, json!([])));
        let (st, _) = get_json(&app, "/api/library/doc?book=notes").await;
        assert_eq!(st, StatusCode::BAD_REQUEST);

        // Index it (the cache goes to a scratch dir), then read it as docs.
        // SAFETY: no other test reads XDG_CACHE_HOME.
        unsafe { std::env::set_var("XDG_CACHE_HOME", dir.path().join("cache")) };
        let file = dir.path().join("library.toml");
        let mut lib = Library::open(&file).unwrap();
        lib.build(false, &mut |_| {}).unwrap();
        let app = router(state(Vault::open(&vault).unwrap()), None);
        let (_, v) = get_json(&app, "/api/library/docs?book=notes").await;
        assert_eq!(v[0]["book"], "notes");
        assert_eq!(v[0]["slug"], "effet-rk");
        let (st, v) = get_json(&app, "/api/library/doc?book=notes&loc=effet-rk").await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(v["text"], "La Traque.\n");
        assert_eq!(v["pages"][0]["loc"], "effet-rk");
        let (_, v) = get_json(&app, "/api/library/citations?book=notes&section=effet-rk").await;
        assert_eq!(v[0]["id"], "cite");
        let (st, _) = get_json(&app, "/api/library/citations?book=notes&section=nope").await;
        assert_eq!(st, StatusCode::BAD_REQUEST);

        // Opening a PDF starts a program: JSON only, loopback pages only,
        // and only for a book that is a PDF.
        let post = |origin: &str, ctype: &str| {
            Request::builder()
                .method("POST")
                .uri("/api/library/open")
                .header("origin", origin)
                .header("content-type", ctype)
                .body(Body::from(r#"{"book": "notes"}"#))
                .unwrap()
        };
        let st = |r: Request<Body>| {
            let app = app.clone();
            async move { app.oneshot(r).await.unwrap().status() }
        };
        assert_eq!(
            st(post("https://evil.com", "application/json")).await,
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            st(post("http://127.0.0.1:7700", "text/plain")).await,
            StatusCode::UNSUPPORTED_MEDIA_TYPE
        );
        assert_eq!(
            st(post("http://127.0.0.1:7700", "application/json")).await,
            StatusCode::BAD_REQUEST
        );
    }
}
