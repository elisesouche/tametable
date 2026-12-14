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
                    .filter(|p| p.join(".tametable").join("config.toml").exists())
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
    }
    Ok(())
}
