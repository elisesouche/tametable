use anyhow::Context;
use clap::{Parser, Subcommand};
use std::path::PathBuf;
use tametable_core::{Config, Recents, Vault};

#[derive(Parser)]
#[command(
    name = "tametable",
    about = "Prep RPG campaigns from a plain-text vault"
)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Create an empty vault.
    Init {
        dir: PathBuf,
        #[arg(long, default_value = "generic")]
        game: String,
    },
    /// Serve the UI and API on localhost.
    Serve {
        /// Vault folder. Defaults to the last vault you opened.
        vault: Option<PathBuf>,
        #[arg(long, default_value_t = 7700)]
        port: u16,
        /// Built frontend directory (defaults to the repo's web/dist).
        #[arg(long)]
        web: Option<PathBuf>,
    },
    /// Report broken links, layout problems and scene graph issues.
    Check {
        #[arg(default_value = ".")]
        vault: PathBuf,
    },
    /// Look up `geo` from the `address` of records that have one, using
    /// OpenStreetMap Nominatim. Only the address text is sent to that service.
    Geocode {
        #[arg(default_value = ".")]
        vault: PathBuf,
        /// Also replace a `geo` that is already set.
        #[arg(long)]
        force: bool,
        /// Show what would change without writing.
        #[arg(long)]
        dry_run: bool,
    },
    /// Rename a record and rewrite every link to it.
    Rename {
        id: String,
        new_id: String,
        #[arg(long, default_value = ".")]
        vault: PathBuf,
    },
    /// Serve the vault and its library to an LLM agent over MCP (stdio),
    /// read-only. Claude Code: `claude --mcp-config` with
    /// `{"mcpServers":{"tametable":{"command":"tametable","args":["mcp","<vault>"]}}}`.
    Mcp {
        #[arg(default_value = ".")]
        vault: PathBuf,
    },
    /// The game's books: build the index, check extraction, search.
    Library {
        #[command(subcommand)]
        cmd: LibCmd,
    },
}

#[derive(Subcommand)]
enum LibCmd {
    /// Write a starter library.toml listing every PDF under DIR.
    Init { dir: PathBuf },
    /// Extract what changed and (re)build the search index.
    Index {
        /// A vault (its config names the library), a library.toml, or a
        /// folder holding one.
        #[arg(default_value = ".")]
        target: PathBuf,
        /// Extract and index every book again.
        #[arg(long)]
        force: bool,
    },
    /// Per book: units, those still unreadable after OCR, art pages, OCR pages.
    Check {
        #[arg(default_value = ".")]
        target: PathBuf,
        /// List the unreadable locators.
        #[arg(long, short)]
        verbose: bool,
    },
    /// Full-text search.
    Search {
        query: String,
        #[arg(long, default_value = ".")]
        target: PathBuf,
        #[arg(long)]
        book: Option<String>,
        #[arg(long)]
        kind: Option<String>,
        #[arg(long, default_value_t = 10)]
        limit: usize,
    },
}

/// The library manifest for a vault, a manifest file, or a folder holding
/// `library.toml`.
fn manifest_of(target: &std::path::Path) -> anyhow::Result<PathBuf> {
    if target.is_file() {
        return Ok(target.to_path_buf());
    }
    if tametable_core::config::is_vault(target) {
        let config = Config::load(target)?;
        return config.library_path(target).with_context(|| {
            format!(
                "{} has no `library = \"…/library.toml\"` in .tametable/config.toml",
                target.display()
            )
        });
    }
    let f = target.join("library.toml");
    anyhow::ensure!(
        f.is_file(),
        "no vault or library.toml at {}",
        target.display()
    );
    Ok(f)
}

/// `1-3, 7, 9-12`.
fn ranges(locs: &[&str]) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut run: Option<(i64, i64)> = None;
    let flush = |run: &mut Option<(i64, i64)>, out: &mut Vec<String>| {
        if let Some((a, b)) = run.take() {
            out.push(if a == b {
                a.to_string()
            } else {
                format!("{a}-{b}")
            });
        }
    };
    for l in locs {
        match (l.parse::<i64>(), run) {
            (Ok(n), Some((a, b))) if n == b + 1 => run = Some((a, n)),
            (Ok(n), _) => {
                flush(&mut run, &mut out);
                run = Some((n, n));
            }
            (Err(_), _) => {
                flush(&mut run, &mut out);
                out.push(l.to_string());
            }
        }
    }
    flush(&mut run, &mut out);
    out.join(", ")
}

fn library(cmd: LibCmd) -> anyhow::Result<()> {
    use tametable_library::{Library, index::Filters};
    match cmd {
        LibCmd::Init { dir } => {
            let file = dir.join("library.toml");
            anyhow::ensure!(!file.exists(), "{} already exists", file.display());
            let m = tametable_library::manifest::starter(&dir)?;
            std::fs::write(&file, m.to_toml())?;
            println!(
                "{} books in {}; edit titles and kinds",
                m.books.len(),
                file.display()
            );
        }
        LibCmd::Index { target, force } => {
            let mut lib = Library::open(&manifest_of(&target)?)?;
            // progress goes to stderr, at most every few seconds
            let last = std::sync::Mutex::new((std::time::Instant::now(), 0usize, ""));
            let started = std::time::Instant::now();
            let sink = |p: &tametable_library::Progress| {
                let mut l = last.lock().unwrap();
                let moved = (p.done, p.phase) != (l.1, l.2);
                if moved || l.0.elapsed().as_secs() >= 5 {
                    let t = started.elapsed().as_secs();
                    eprintln!("[{}:{:02}] {}", t / 60, t % 60, p.line());
                    *l = (std::time::Instant::now(), p.done, p.phase);
                }
            };
            lib.build_with(
                force,
                &mut |l| println!("{l}"),
                &tametable_library::Watch::new(&sink, None),
            )?;
            println!("index: {}", lib.cache.join("index").display());
        }
        LibCmd::Check { target, verbose } => {
            let lib = Library::open(&manifest_of(&target)?)?;
            anyhow::ensure!(
                lib.indexed(),
                "not indexed yet; run `tametable library index`"
            );
            let stats = lib.stats();
            let (mut units, mut unreadable, mut ocr) = (0, 0, 0);
            let mut errors = 0;
            for b in &lib.manifest.books {
                let Some(st) = stats.get(&b.id) else {
                    println!("{:<28} not indexed", b.id);
                    continue;
                };
                if let Some(e) = &st.error {
                    errors += 1;
                    println!("{:<28} ERROR {e}", b.id);
                    continue;
                }
                units += st.units;
                unreadable += st.unreadable;
                ocr += st.ocr;
                println!(
                    "{:<28} {:>4} units  {:>3} unreadable  {:>3} art/title  {:>3} read by OCR",
                    b.id, st.units, st.unreadable, st.sparse, st.ocr
                );
                if verbose && st.unreadable > 0 {
                    let us = lib.units(&b.id)?;
                    let locs: Vec<&str> = us
                        .iter()
                        .filter(|u| u.flag.is_some_and(|f| f.needs_repair()))
                        .map(|u| u.loc.as_str())
                        .collect();
                    println!("    unreadable: {}", ranges(&locs));
                }
            }
            println!(
                "{} books, {units} units, {unreadable} unreadable, {ocr} read by OCR, {errors} error(s)",
                lib.manifest.books.len()
            );
        }
        LibCmd::Search {
            query,
            target,
            book,
            kind,
            limit,
        } => {
            let lib = Library::open(&manifest_of(&target)?)?;
            let f = Filters {
                book: book.as_deref(),
                kind: kind.as_deref(),
            };
            for h in lib.search(&query, &f, limit)? {
                println!(
                    "{:.1} {} {}  {}\n    {}",
                    h.score, h.book_title, h.label, h.citation, h.snippet
                );
            }
        }
    }
    Ok(())
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    match Cli::parse().cmd {
        Cmd::Init { dir, game } => {
            Vault::init(
                &dir,
                &Config {
                    game,
                    ..Config::default()
                },
            )?;
            println!("Initialized vault in {}", dir.display());
        }
        Cmd::Serve { vault, port, web } => {
            let recents_file = Recents::default_path();
            // No vault given: the last one if it is still there, else start
            // empty and let the UI offer to open or create one (SPC v v).
            let v = match vault {
                Some(p) => {
                    Some(Vault::open(&p).with_context(|| format!("opening {}", p.display()))?)
                }
                None => Recents::load(recents_file.clone())
                    .last()
                    .filter(|p| tametable_core::config::is_vault(p))
                    .and_then(|p| Vault::open(p).ok()),
            };
            let web = web.or_else(|| {
                Some(PathBuf::from(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../../web/dist"
                )))
            });
            tametable_server::serve(
                v,
                tametable_server::ServeOptions {
                    addr: ([127, 0, 0, 1], port).into(),
                    web_dir: web,
                    recents_file,
                },
            )
            .await?;
        }
        Cmd::Check { vault } => {
            let v = Vault::open(&vault)?;
            println!("{} records", v.records.len());
            for i in &v.issues {
                println!("{}", serde_json::to_string(i)?);
            }
            if !v.issues.is_empty() {
                println!("{} issue(s)", v.issues.len());
                std::process::exit(1);
            }
        }
        Cmd::Geocode {
            vault,
            force,
            dry_run,
        } => {
            let mut v = Vault::open(&vault)?;
            let mut todo: Vec<(String, String)> = v
                .records
                .values()
                .filter(|r| force || !r.fields.contains_key("geo"))
                .filter_map(|r| {
                    Some((r.id.clone(), r.fields.get("address")?.as_str()?.to_string()))
                })
                .collect();
            todo.sort();
            for (id, address) in todo {
                let hits = tametable_server::geocode::search_blocking(&address, 1)
                    .map_err(anyhow::Error::msg)?;
                let Some(h) = hits.first() else {
                    println!("{id}: no result for \"{address}\"");
                    continue;
                };
                println!("{id}: {:.5}, {:.5}  {}", h.lat, h.lon, h.label);
                if !dry_run {
                    let geo = serde_json::json!([
                        (h.lat * 1e5).round() / 1e5,
                        (h.lon * 1e5).round() / 1e5
                    ]);
                    v.set_field(&id, "geo", Some(&geo))?;
                }
            }
        }
        Cmd::Rename { id, new_id, vault } => {
            let mut v = Vault::open(&vault)?;
            let (new_id, n) = v.rename(&id, &new_id)?;
            println!("{id} -> {new_id}, {n} link(s) rewritten");
        }
        Cmd::Library { cmd } => library(cmd)?,
        Cmd::Mcp { vault } => tametable_mcp::serve_stdio(&vault).await?,
    }
    Ok(())
}
