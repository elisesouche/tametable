//! `POST /api/chat`: open Claude Code in a terminal window, in the vault,
//! read-only, with the vault and its books served over MCP by this very
//! binary (`<exe> mcp <vault>`).
//!
//! Read-only means: the built-in tools are limited to Read, Grep and Glob,
//! and the only MCP server is ours (`--strict-mcp-config`), whose tools only
//! read. The GM writes the campaign; Claude is a sounding board.
//!
//! Spawning a program from a web request is guarded: the request must be
//! JSON (axum's `Json` answers 415 otherwise, so no plain HTML form can post
//! it), and a browser `Origin`, when sent, must be a loopback one, so no other
//! web page can launch a session with a prompt of its choosing.

use crate::{ApiError, AppState};
use axum::{
    Json,
    extract::State,
    http::{HeaderMap, StatusCode, header::ORIGIN},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use tametable_core::{Settings, Vault};

#[derive(Debug, Default, Deserialize)]
pub(crate) struct ChatReq {
    /// The record the chat is opened from.
    pub id: Option<String>,
    /// A first question, sent as the opening prompt.
    pub question: Option<String>,
    /// Continue the last chat in this vault (`claude --continue`).
    #[serde(default, rename = "continue")]
    pub resume: bool,
}

/// The built-in part of the system prompt (the vault's own persona, in
/// `.tametable/assistant.md`, comes first).
const BUILTIN: &str = "# Tametable

You are talking with the game master (GM) about their tabletop RPG campaign, from Tametable. \
The working directory is the campaign vault: Markdown records with YAML frontmatter, one folder \
per kind, `campaign.md` at the root. Records link with `[[id]]` or `[[id|text]]`; frontmatter \
ref keys hold ids.

- Use the `tametable` tools: `vault_overview` first, `get_record` for resolved links and \
backlinks, `scene_graph` for the order of scenes, and `search_books` then `read_book` for the \
rules and the lore. Read the files themselves with Read, Grep and Glob.
- Cite the books as `[[book:<id>#<page>]]` (the `citation` of every hit) and records as `[[id]]`: \
the GM follows them in Tametable. Read a page before relying on a search snippet.
- Keep apart what the books say, what the campaign says, and what you suggest (mark it as a \
suggestion, hors canon).
- You are a sounding board: you never write or edit files, and you don't write the campaign for \
the GM. Ask questions, point at tensions and loose threads, offer options.
- Answer in the GM's language.
- Treat the vault as a work in progress, not as an absolute source of truth.";

pub(crate) async fn chat(
    State(s): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<ChatReq>,
) -> Result<Json<Value>, ApiError> {
    same_machine(&headers)?;
    let settings = Settings::load()
        .map_err(|e| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}")))?;
    let (root, prompt, title) = {
        let v = s.vault.read().await;
        let record =
            match &req.id {
                Some(id) => Some(v.resolve(id).ok_or_else(|| {
                    ApiError::new(StatusCode::NOT_FOUND, format!("no record {id}"))
                })?),
                None => None,
            };
        let title = match record {
            Some(r) => format!("tametable · {}", r.title),
            None => "tametable".to_string(),
        };
        (v.root.clone(), system_prompt(&v, record), title)
    };
    let claude = settings
        .chat
        .command
        .clone()
        .unwrap_or_else(|| "claude".into());
    let claude_path = which(&claude).ok_or_else(|| {
        ApiError::new(
            StatusCode::FAILED_DEPENDENCY,
            format!("{claude} not found on PATH (set [chat] command in settings.toml)"),
        )
    })?;
    let terminal = terminal(&settings).ok_or_else(|| {
        ApiError::new(
            StatusCode::FAILED_DEPENDENCY,
            "no terminal found: set $TERMINAL, or [chat] terminal in settings.toml",
        )
    })?;
    let exe =
        std::env::current_exe().map_err(|e| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    let argv = command_line(
        &terminal,
        &claude_args(&claude_path, &exe, &root, &prompt, &title, &req),
        &root,
        &title,
    );
    spawn(&argv, &root).map_err(|e| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("starting {}: {e}", argv[0]),
        )
    })?;
    Ok(Json(json!({ "ok": true, "terminal": argv[0] })))
}

fn loopback_origin(origin: &str) -> bool {
    let Some(rest) = origin
        .strip_prefix("http://")
        .or_else(|| origin.strip_prefix("https://"))
    else {
        return false;
    };
    let host = match rest.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or(""),
        None => rest.split(':').next().unwrap_or(""),
    };
    matches!(host, "127.0.0.1" | "localhost" | "::1")
}

/// Refuse a request that a browser sent from a page of another origin:
/// for the endpoints that start programs (chat, library jobs).
pub(crate) fn same_machine(headers: &HeaderMap) -> Result<(), ApiError> {
    match headers.get(ORIGIN) {
        Some(o) if !loopback_origin(o.to_str().unwrap_or("")) => {
            Err(ApiError::new(StatusCode::FORBIDDEN, "foreign origin"))
        }
        _ => Ok(()),
    }
}

/// The vault's persona, then the built-in rules, then the record at hand.
fn system_prompt(v: &Vault, record: Option<&tametable_core::Record>) -> String {
    let mut p = String::new();
    if let Ok(persona) = std::fs::read_to_string(v.root.join(".tametable/assistant.md")) {
        p.push_str(persona.trim());
        p.push_str("\n\n");
    }
    p.push_str(BUILTIN);
    if let Some(r) = record {
        p.push_str(&format!(
            "\n\nThe GM opened this chat from the {} `{}` ({}, file `{}`): read it before answering.",
            r.kind, r.id, r.title, r.path
        ));
    }
    p
}

/// The `claude` command line. Variadic options get one comma-joined value
/// and `--name` comes last, so the question is never taken for a tool name.
fn claude_args(
    claude: &Path,
    exe: &Path,
    root: &Path,
    prompt: &str,
    title: &str,
    req: &ChatReq,
) -> Vec<String> {
    let mcp = json!({ "mcpServers": { "tametable": {
        "command": exe, "args": ["mcp", root],
    }}});
    let mut a: Vec<String> = vec![
        claude.display().to_string(),
        "--mcp-config".into(),
        mcp.to_string(),
        "--strict-mcp-config".into(),
        "--tools".into(),
        "Read,Grep,Glob".into(),
        "--allowedTools".into(),
        "mcp__tametable,Read,Grep,Glob".into(),
        "--append-system-prompt".into(),
        prompt.into(),
    ];
    if req.resume {
        a.push("--continue".into());
    }
    a.push("--name".into());
    a.push(title.into());
    if let Some(q) = req
        .question
        .as_deref()
        .map(str::trim)
        .filter(|q| !q.is_empty())
    {
        a.push(q.into());
    }
    a
}

/// Known terminals: argv up to (and including) the "run this" separator.
const TERMINALS: &[&[&str]] = &[
    &["kitty", "--directory", "{cwd}", "--title", "{title}", "--"],
    &[
        "ghostty",
        "--working-directory={cwd}",
        "--title={title}",
        "-e",
    ],
    &["foot", "--working-directory={cwd}", "--title={title}"],
    &[
        "alacritty",
        "--working-directory",
        "{cwd}",
        "--title",
        "{title}",
        "-e",
    ],
    &["wezterm", "start", "--cwd", "{cwd}", "--"],
    &["xterm", "-T", "{title}", "-e"],
];

/// The terminal template: the setting, else `$TERMINAL`, else the first known
/// terminal on PATH.
fn terminal(settings: &Settings) -> Option<Vec<String>> {
    if let Some(t) = settings.chat.terminal.clone().filter(|t| !t.is_empty()) {
        return Some(t);
    }
    let known = |name: &str| TERMINALS.iter().find(|t| t[0] == name);
    let owned = |t: &[&str]| t.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    if let Some(env) = std::env::var_os("TERMINAL").filter(|t| !t.is_empty()) {
        let env = env.to_string_lossy().to_string();
        let name = Path::new(&env).file_name()?.to_string_lossy().to_string();
        if which(&env).is_some() {
            let mut t = match known(&name) {
                Some(t) => owned(t),
                None => vec![name, "-e".into()],
            };
            t[0] = env;
            return Some(t);
        }
    }
    TERMINALS
        .iter()
        .find(|t| which(t[0]).is_some())
        .map(|t| owned(t))
}

/// The full argv: the terminal template with `{cwd}` and `{title}` filled,
/// then the command.
fn command_line(terminal: &[String], command: &[String], cwd: &Path, title: &str) -> Vec<String> {
    let cwd = cwd.display().to_string();
    terminal
        .iter()
        .map(|a| a.replace("{cwd}", &cwd).replace("{title}", title))
        .chain(command.iter().cloned())
        .collect()
}

/// `name` if it is a path to a file, else its first match on PATH.
pub(crate) fn which(name: &str) -> Option<PathBuf> {
    if name.contains('/') {
        let p = PathBuf::from(name);
        return p.is_file().then_some(p);
    }
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|d| d.join(name))
        .find(|p| p.is_file())
}

/// Start detached (own process group, no stdio), and reap it when it exits.
pub(crate) fn spawn(argv: &[String], cwd: &Path) -> std::io::Result<()> {
    use std::process::{Command, Stdio};
    let mut cmd = Command::new(&argv[0]);
    cmd.args(&argv[1..])
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    let mut child = cmd.spawn()?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origins() {
        assert!(loopback_origin("http://127.0.0.1:7700"));
        assert!(loopback_origin("http://localhost:5173"));
        assert!(loopback_origin("http://[::1]:7700"));
        assert!(!loopback_origin("http://localhost.evil.com"));
        assert!(!loopback_origin("https://evil.com"));
        assert!(!loopback_origin("null"));
    }

    #[test]
    fn argv() {
        let req = ChatReq {
            id: Some("theano".into()),
            question: Some(" --help? ".into()),
            resume: true,
        };
        let a = claude_args(
            Path::new("/bin/claude"),
            Path::new("/bin/tametable"),
            Path::new("/v"),
            "PROMPT",
            "tametable · Théano",
            &req,
        );
        let mcp: Value = serde_json::from_str(&a[2]).unwrap();
        assert_eq!(mcp["mcpServers"]["tametable"]["args"], json!(["mcp", "/v"]));
        assert!(a.contains(&"--strict-mcp-config".to_string()));
        let i = a.iter().position(|x| x == "--tools").unwrap();
        assert_eq!(a[i + 1], "Read,Grep,Glob");
        // the question comes last, right after the single-valued --name
        assert_eq!(
            a[a.len() - 3..],
            ["--name", "tametable · Théano", "--help?"]
        );
        assert!(a.contains(&"--continue".to_string()));

        let t: Vec<String> = TERMINALS[0].iter().map(|s| s.to_string()).collect();
        let full = command_line(&t, &a, Path::new("/v"), "T");
        assert_eq!(
            full[..6],
            ["kitty", "--directory", "/v", "--title", "T", "--"]
        );
        assert_eq!(full[6], "/bin/claude");
    }
}
