mod import;

use anyhow::Context;
use clap::{Parser, Subcommand};
use std::path::PathBuf;
use tametable_core::{Config, Vault};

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
        #[arg(default_value = ".")]
        vault: PathBuf,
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
    /// Rename a record and rewrite every link to it.
    Rename {
        id: String,
        new_id: String,
        #[arg(long, default_value = ".")]
        vault: PathBuf,
    },
    /// Import an Org-mode campaign folder into a new vault (the source is
    /// only read).
    ImportOrg {
        src: PathBuf,
        #[arg(long)]
        out: PathBuf,
        #[arg(long, default_value = "nephilim")]
        game: String,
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
            let v = Vault::open(&vault).with_context(|| format!("opening {}", vault.display()))?;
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
        Cmd::Rename { id, new_id, vault } => {
            let mut v = Vault::open(&vault)?;
            let (new_id, n) = v.rename(&id, &new_id)?;
            println!("{id} -> {new_id}, {n} link(s) rewritten");
        }
        Cmd::ImportOrg { src, out, game } => {
            let report = import::import_org(&src, &out, &game)?;
            print!("{report}");
        }
    }
    Ok(())
}
