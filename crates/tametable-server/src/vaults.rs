//! The vault being served: its raw files, the recent vaults, and switching
//! to another one at runtime.

use crate::events::spawn_watcher;
use crate::{ApiError, ApiResult, AppState, library, reply};
use axum::{
    Json,
    extract::State,
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use tametable_core::config::is_vault;
use tametable_core::{Config, Vault};
use tower::ServiceExt;
use tower_http::services::ServeDir;

/// `GET /files/*`: raw vault files, resolved against the *current* vault root.
pub(crate) async fn files(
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

fn vault_name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| p.display().to_string())
}

/// `GET /api/vaults`: the vault served (empty when none) and the recent ones.
pub(crate) async fn list(State(s): State<AppState>) -> Json<Value> {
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
pub(crate) struct OpenBody {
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

/// `POST /api/vault/open {path, create?, game?}`: serve another vault (made
/// first when `create` and the folder is missing or empty). Clients get a
/// `{"type":"vault"}` message and reload.
pub(crate) async fn open(State(s): State<AppState>, Json(b): Json<OpenBody>) -> ApiResult {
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
