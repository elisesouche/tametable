//! Tametable as a desktop app: the same axum server as `tametable serve`,
//! started in-process on a loopback port, with the UI baked into the binary
//! and shown in a native webview. The UI is unchanged: it still talks to
//! `/api`, `/files` and `/ws` on its own origin.
//!
//! The vault is the argument, else the last one opened. With neither, the
//! server starts empty and the UI itself asks for a vault (`SPC v v`).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::net::TcpListener;
use std::path::PathBuf;

use anyhow::Context;
use tametable_core::config::is_vault;
use tametable_core::{Recents, Vault};
use tametable_server::{ServeOptions, serve_on};
use tauri::webview::NewWindowResponse;
use tauri::{AppHandle, Url, WebviewUrl, WebviewWindowBuilder};
use tauri_plugin_dialog::{DialogExt, MessageDialogKind};
use tauri_plugin_opener::OpenerExt;

/// Fixed (not random) so the webview's origin, and with it the layout kept in
/// localStorage, survives restarts. Differs from the CLI's 7700 so both can run.
const PREFERRED_PORT: u16 = 7711;

fn main() {
    // `tametable-desktop mcp <vault>`: the MCP server for a chat started
    // from the app (it runs `current_exe() mcp <vault>`), no window.
    if std::env::args_os().nth(1).is_some_and(|a| a == "mcp") {
        let vault = std::env::args_os().nth(2).map_or_else(|| PathBuf::from("."), PathBuf::from);
        let rt = tokio::runtime::Runtime::new().expect("tokio runtime");
        if let Err(e) = rt.block_on(tametable_mcp::serve_stdio(&vault)) {
            eprintln!("tametable mcp: {e:#}");
            std::process::exit(1);
        }
        return;
    }
    let arg = std::env::args_os().nth(1).map(PathBuf::from);
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .setup(move |app| {
            let handle = app.handle().clone();
            if let Err(e) = start(&handle, arg.clone()) {
                let app = handle.clone();
                handle
                    .dialog()
                    .message(format!("{e:#}"))
                    .title("Tametable")
                    .kind(MessageDialogKind::Error)
                    .show(move |_| app.exit(1));
            }
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running Tametable");
}

fn start(app: &AppHandle, arg: Option<PathBuf>) -> anyhow::Result<()> {
    let vault = match arg {
        Some(path) => {
            Some(Vault::open(&path).with_context(|| format!("opening {}", path.display()))?)
        }
        None => Recents::load(Recents::default_path())
            .last()
            .filter(|p| is_vault(p))
            .and_then(|p| Vault::open(p).ok()),
    };
    let url = start_server(vault)?;
    build_window(app, url)
}

/// Bind a loopback port and serve the vault and the embedded UI on it.
fn start_server(vault: Option<Vault>) -> anyhow::Result<Url> {
    let listener = TcpListener::bind(("127.0.0.1", PREFERRED_PORT))
        .or_else(|_| TcpListener::bind(("127.0.0.1", 0)))
        .context("no free local port")?;
    listener.set_nonblocking(true)?;
    let port = listener.local_addr()?.port();

    tauri::async_runtime::spawn(async move {
        let result = async {
            let listener = tokio::net::TcpListener::from_std(listener)?;
            serve_on(
                listener,
                vault,
                ServeOptions {
                    addr: ([127, 0, 0, 1], port).into(),
                    web_dir: None, // the embedded UI
                    recents_file: Recents::default_path(),
                },
            )
            .await
        }
        .await;
        if let Err(e) = result {
            eprintln!("server stopped: {e:#}");
        }
    });
    Ok(format!("http://127.0.0.1:{port}/").parse()?)
}

fn build_window(app: &AppHandle, url: Url) -> anyhow::Result<()> {
    let nav_app = app.clone();
    let new_app = app.clone();
    WebviewWindowBuilder::new(app, "main", WebviewUrl::External(url))
        .title("Tametable")
        .inner_size(1400.0, 900.0)
        .min_inner_size(800.0, 500.0)
        // Only the app itself loads in the window; links to the outside
        // (StreetView, …) go to the system browser.
        .on_navigation(move |to| {
            let ours = matches!(to.host_str(), Some("127.0.0.1")) || to.scheme() == "about";
            if !ours {
                let _ = nav_app.opener().open_url(to.as_str(), None::<&str>);
            }
            ours
        })
        // `target="_blank"` and `window.open` never open an in-app window.
        .on_new_window(move |to, _| {
            let _ = new_app.opener().open_url(to.as_str(), None::<&str>);
            NewWindowResponse::Deny
        })
        .build()?;
    Ok(())
}
