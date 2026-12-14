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
    /// Per book: units, units the quality gate flagged, repairs, sections.
    Check {
        #[arg(default_value = ".")]
        target: PathBuf,
        /// List the flagged locators.
        #[arg(long, short)]
        verbose: bool,
    },
    /// Run the LLM stages (`claude -p`, your login): repair flagged pages,
    /// build tables of contents, summarize sections and gather a glossary.
    /// Resumable; never overwrites a file you edited. Try --dry-run first.
    Enrich {
        #[arg(default_value = ".")]
        target: PathBuf,
        /// Only these books (repeatable); default: all.
        #[arg(long = "book", short)]
        books: Vec<String>,
        /// Stage: transcribe flagged pages from their image.
        #[arg(long)]
        repair: bool,
        /// Stage: tables of contents (PDF outline, else the LLM).
        #[arg(long)]
        toc: bool,
        /// Stage: section summaries and the glossary.
        #[arg(long)]
        sections: bool,
        /// Repair exactly these pages (e.g. 3,7-9), flagged or not; one book.
        #[arg(long)]
        pages: Option<String>,
        /// Redo what was generated already (your edits are kept).
        #[arg(long)]
        force: bool,
        /// Count the calls; call and write nothing.
        #[arg(long)]
        dry_run: bool,
        /// Stop starting calls once their reported cost reaches this.
        #[arg(long)]
        budget_usd: Option<f64>,
        /// Parallel calls (default: [llm] jobs in settings.toml, else 4).
        #[arg(long)]
        jobs: Option<usize>,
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
        /// unit, section or entity.
        #[arg(long)]
        doctype: Option<String>,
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
            lib.build(force, &mut |l| println!("{l}"))?;
            println!("index: {}", lib.cache.join("index").display());
        }
        LibCmd::Enrich {
            target,
            books,
            repair,
            toc,
            sections,
            pages,
            force,
            dry_run,
            budget_usd,
            jobs,
        } => {
            let mut llm = tametable_core::Settings::load()?.llm;
            if let Some(j) = jobs {
                llm.jobs = j;
            }
            let mut lib = Library::open(&manifest_of(&target)?)?;
            anyhow::ensure!(
                lib.indexed(),
                "not indexed yet; run `tametable library index`"
            );
            let opts = tametable_library::enrich::Options {
                books,
                repair,
                toc,
                sections,
                pages: pages
                    .as_deref()
                    .map(expand_pages)
                    .transpose()?
                    .unwrap_or_default(),
                force,
                dry_run,
                budget_usd,
                ..Default::default()
            };
            let r = lib.enrich(&llm, &opts, &mut |l| eprintln!("{l}"))?;
            if dry_run {
                println!(
                    "{} call(s), ~{}k tokens of text in; nothing was called or written",
                    r.calls,
                    r.input_chars / 4000
                );
                return Ok(());
            }
            println!(
                "{} done, {} failed, {} kept (edited by hand), {} written without the LLM; reported cost ${:.2}{}",
                r.done,
                r.failed,
                r.kept,
                r.written,
                r.cost_usd,
                if r.stopped_by_budget {
                    " (budget reached)"
                } else {
                    ""
                }
            );
            if r.done + r.written > 0 {
                lib.build(false, &mut |l| println!("{l}"))?;
            }
        }
        LibCmd::Check { target, verbose } => {
            let lib = Library::open(&manifest_of(&target)?)?;
            anyhow::ensure!(
                lib.indexed(),
                "not indexed yet; run `tametable library index`"
            );
            let stats = lib.stats();
            let (mut units, mut flagged, mut unrepaired) = (0, 0, 0);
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
                flagged += st.flagged;
                unrepaired += st.unrepaired;
                println!(
                    "{:<28} {:>4} units  {:>3} flagged  {:>3} to repair  {:>3} repaired  {:>3} sections  {:>4} entities",
                    b.id,
                    st.units,
                    st.flagged,
                    st.unrepaired,
                    st.repaired,
                    st.sections,
                    st.entities
                );
                if verbose && st.unrepaired > 0 {
                    let us = lib.units(&b.id)?;
                    let locs: Vec<&str> = us
                        .iter()
                        .filter(|u| {
                            u.flag.is_some()
                                && u.method == tametable_library::units::Method::Extracted
                        })
                        .map(|u| u.loc.as_str())
                        .collect();
                    println!("    to repair: {}", ranges(&locs));
                }
            }
            println!(
                "{} books, {units} units, {flagged} flagged, {unrepaired} to repair, {errors} error(s)",
                lib.manifest.books.len()
            );
        }
        LibCmd::Search {
            query,
            target,
            book,
            kind,
            doctype,
            limit,
        } => {
            let lib = Library::open(&manifest_of(&target)?)?;
            let f = Filters {
                book: book.as_deref(),
                kind: kind.as_deref(),
                doctype: doctype.as_deref(),
            };
            for h in lib.search(&query, &f, limit)? {
                let title = if h.title.is_empty() {
                    String::new()
                } else {
                    format!(" «{}»", h.title)
                };
                println!(
                    "{:.1} [{}] {} {}{title}  {}\n    {}",
                    h.score, h.doctype, h.book_title, h.label, h.citation, h.snippet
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

/// `3,7-9` → `["3", "7", "8", "9"]`.
fn expand_pages(spec: &str) -> anyhow::Result<Vec<String>> {
    let mut out = Vec::new();
    for part in spec.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        match part.split_once('-') {
            Some((a, b)) => {
                let (a, b): (u32, u32) = (a.trim().parse()?, b.trim().parse()?);
                anyhow::ensure!(a <= b && b - a < 10_000, "bad page range {part}");
                out.extend((a..=b).map(|n| n.to_string()));
            }
            None => out.push(part.to_string()),
        }
    }
    Ok(out)
}
