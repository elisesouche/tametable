//! Telling the clients what changed: the `changed` WebSocket message, sent
//! after API mutations and file-watcher reloads, and the WebSocket itself.

use crate::{ApiError, AppState};
use axum::{
    extract::{State, WebSocketUpgrade, ws::Message},
    response::Response,
};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::PathBuf;
use tametable_core::vault::{is_temp_file, trash_dir};
use tametable_core::{Vault, VaultError};
use tokio::sync::broadcast::error::RecvError;

/// Snapshot of `id -> hash`, to diff the vault after a reload.
pub(crate) fn hashes(v: &Vault) -> HashMap<String, String> {
    v.records
        .iter()
        .map(|(k, r)| (k.clone(), r.hash.clone()))
        .collect()
}

/// The `changed` WebSocket message: records whose hash differs from `before`,
/// and records that disappeared. `renamed` (old id, new id) lets clients
/// showing the old id follow it.
pub(crate) fn change_message(
    before: &HashMap<String, String>,
    v: &Vault,
    renamed: Option<(&str, &str)>,
) -> Value {
    let after = hashes(v);
    let mut changed: Vec<&String> = after
        .iter()
        .filter(|(k, h)| before.get(*k) != Some(*h))
        .map(|(k, _)| k)
        .collect();
    let mut deleted: Vec<&String> = before.keys().filter(|k| !after.contains_key(*k)).collect();
    changed.sort();
    deleted.sort();
    let mut msg = json!({"type": "changed", "changed": changed, "deleted": deleted});
    if let Some((from, to)) = renamed {
        msg["renamed"] = json!({ from: to });
    }
    msg
}

/// Tell clients what an API mutation changed. The mutation reloads the vault
/// itself, so the watcher event that follows finds no difference: without this,
/// an open editor would never reload a record the API wrote (geo, renames…).
pub(crate) fn announce(
    s: &AppState,
    before: &HashMap<String, String>,
    v: &Vault,
    renamed: Option<(&str, &str)>,
) {
    let _ = s
        .events
        .send(change_message(before, v, renamed).to_string());
}

/// Run an API mutation under the write lock, then announce what it changed.
pub(crate) async fn mutate<T>(
    s: &AppState,
    f: impl FnOnce(&mut Vault) -> Result<T, VaultError>,
) -> Result<T, ApiError> {
    let mut v = s.vault.write().await;
    let before = hashes(&v);
    let out = f(&mut v)?;
    announce(s, &before, &v, None);
    Ok(out)
}

/// Watch the vault folder; on change, reload and broadcast what changed.
/// Dropping the returned value stops the watcher.
pub(crate) fn spawn_watcher(
    state: AppState,
    root: PathBuf,
) -> anyhow::Result<Box<dyn std::any::Any + Send>> {
    use notify_debouncer_full::{DebouncedEvent, new_debouncer, notify::RecursiveMode};
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Vec<DebouncedEvent>>();
    let mut debouncer = new_debouncer(std::time::Duration::from_millis(150), None, move |res| {
        if let Ok(events) = res {
            let _ = tx.send(events);
        }
    })?;
    debouncer.watch(&root, RecursiveMode::Recursive)?;
    let trash = trash_dir(&root);
    tokio::spawn(async move {
        while let Some(events) = rx.recv().await {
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

/// `GET /ws`: pushes every event to the client. A client may send
/// `{"type":"focus","id"}`, which is passed on to every client (for an
/// editor following the UI, such as Emacs).
pub(crate) async fn ws(State(s): State<AppState>, up: WebSocketUpgrade) -> Response {
    up.on_upgrade(move |socket| async move {
        let (mut tx, mut rx) = socket.split();
        let mut events = s.events.subscribe();
        let send = tokio::spawn(async move {
            loop {
                match events.recv().await {
                    Ok(msg) => {
                        if tx.send(Message::Text(msg.into())).await.is_err() {
                            break;
                        }
                    }
                    // Too slow to keep up: messages were lost. Closing makes the
                    // client reconnect and refetch everything, instead of
                    // waiting forever on a socket that no longer sends.
                    Err(RecvError::Lagged(_)) => {
                        let _ = tx.send(Message::Close(None)).await;
                        break;
                    }
                    Err(RecvError::Closed) => break,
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
