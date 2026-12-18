//! HTTP + WebSocket server over a vault. Binds to localhost only, and
//! refuses requests from other sites (`guard`).
//!
//! - `records`: the record API (read, edit, graphs, map, issues)
//! - `events`: what changed, pushed on `/ws`; the file watcher
//! - `vaults`: raw files, recent vaults, switching vault
//! - `library`: the books; `chat`: Claude Code in a terminal

mod chat;
mod events;
pub mod geocode;
mod guard;
pub mod library;
mod records;
mod vaults;

use axum::{
    Json, Router,
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::Serialize;
use serde_json::{Value, json};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use tametable_core::{Recents, Vault, VaultError};
use tokio::sync::{RwLock, broadcast};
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

impl AppState {
    fn new(vault: Vault, recents: Recents) -> Self {
        AppState {
            vault: Arc::new(RwLock::new(vault)),
            events: broadcast::channel(256).0,
            recents: Arc::new(std::sync::Mutex::new(recents)),
            library: Default::default(),
            watcher: Arc::new(std::sync::Mutex::new(None)),
        }
    }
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

pub fn router(state: AppState, web_dir: Option<PathBuf>) -> Router {
    let api = Router::new()
        .route("/config", get(records::config))
        .route("/records", get(records::list))
        .route(
            "/record",
            get(records::get)
                .put(records::put)
                .post(records::create)
                .delete(records::delete),
        )
        .route("/record/rename", post(records::rename))
        .route("/record/move", post(records::move_kind))
        .route("/record/field", post(records::set_field))
        .route("/record/attach", post(records::attach))
        .route("/record/link-mention", post(records::link_mention))
        .route("/backlinks", get(records::backlinks))
        .route("/mentions", get(records::mentions))
        .route("/search", get(records::search))
        .route("/graph/scenes", get(records::scene_graph))
        .route("/graph/links", get(records::link_graph))
        .route("/places", get(records::places))
        .route("/geocode", get(records::geocode_search))
        .route("/issues", get(records::issues))
        .route("/vaults", get(vaults::list))
        .route("/vault/open", post(vaults::open))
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
        .route("/ws", get(events::ws))
        .route("/files/{*path}", get(vaults::files))
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            guard::require_vault,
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
    // Outermost, so that it covers the UI and unknown paths too.
    app.layer(axum::middleware::from_fn(guard::local_only))
        .with_state(state)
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
    let mut recents = Recents::load(opts.recents_file);
    let vault = vault.unwrap_or_else(Vault::empty);
    let root = (!vault.is_placeholder()).then(|| vault.root.clone());
    if let Some(root) = &root {
        recents.touch(root);
    }
    let state = AppState::new(vault, recents);
    if let Some(root) = root {
        let watcher = events::spawn_watcher(state.clone(), root)?;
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
    use tametable_core::Config;
    use tametable_library::Library;
    use tower::ServiceExt;

    fn state(vault: Vault) -> AppState {
        AppState::new(vault, Recents::load(None))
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

    /// Other sites can neither read nor write the vault: not through a
    /// DNS-rebound name, nor by posting from their pages, nor on `/ws`.
    #[tokio::test]
    async fn other_sites_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        Vault::init(dir.path(), &Config::default()).unwrap();
        let app = router(state(Vault::open(dir.path()).unwrap()), None);
        let send = |method: &str, uri: &str, headers: &[(&str, &str)]| {
            let mut b = Request::builder().method(method).uri(uri);
            for (k, v) in headers {
                b = b.header(*k, *v);
            }
            let app = app.clone();
            let req = b.body(Body::from("x")).unwrap();
            async move { app.oneshot(req).await.unwrap().status() }
        };
        let local = [("host", "127.0.0.1:7700")];
        assert_eq!(send("GET", "/api/records", &local).await, StatusCode::OK);
        assert_eq!(
            send("GET", "/api/records", &[("host", "evil.example:7700")]).await,
            StatusCode::FORBIDDEN
        );
        // a `no-cors` upload: the page cannot read the answer, but the write
        // would happen
        assert_eq!(
            send(
                "POST",
                "/api/record/attach?id=campaign&name=x.txt",
                &[
                    ("host", "127.0.0.1:7700"),
                    ("origin", "https://evil.example")
                ],
            )
            .await,
            StatusCode::FORBIDDEN
        );
        assert!(!dir.path().join("campaign").exists());
        assert_eq!(
            send("GET", "/ws", &[("origin", "https://evil.example")]).await,
            StatusCode::FORBIDDEN
        );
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
