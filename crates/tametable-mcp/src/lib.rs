//! An MCP server (stdio) over a vault and its library, for LLM agents such
//! as Claude Code. Read-only: it never writes a file.
//!
//! The agent reads records with its own file tools; these tools give it
//! what files alone don't: resolved links, backlinks, the scene graph, and
//! the books (full-text search with page citations, pages, glossary).
//!
//! Every call reloads the vault (cheap at this scale), so the GM's edits
//! show up live. The tool logic lives in [`Tools`], plain functions
//! returning JSON, so it is testable without MCP.

use rmcp::{
    ServerHandler, ServiceExt,
    handler::server::{router::tool::ToolRouter, wrapper::Parameters},
    model::{Implementation, ServerCapabilities, ServerConfig},
    schemars, tool, tool_handler, tool_router,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tametable_core::Vault;
use tametable_library::{Library, fold, index::Filters};

const INSTRUCTIONS: &str = "Tools over a tabletop RPG campaign vault (Markdown records with YAML \
frontmatter) and the game's books. Records link with [[id]] or [[id|text]]; frontmatter ref keys \
hold ids. Start with vault_overview, then read record files with your file tools or get_record \
(which also resolves links and backlinks). For rules and lore, use search_books then read_book; \
cite books as [[book:<id>#<page>]] (the `citation` field of every hit). All tools are read-only.";

/// The tool logic, independent of MCP.
pub struct Tools {
    root: PathBuf,
    vault: Mutex<Vault>,
    /// The library cache, when not the default one (tests).
    cache: Option<PathBuf>,
}

impl Tools {
    pub fn open(root: &Path) -> anyhow::Result<Self> {
        let vault = Vault::open(root)?;
        Ok(Tools {
            root: vault.root.clone(),
            vault: Mutex::new(vault),
            cache: None,
        })
    }

    /// Like [`Tools::open`], with the library cache somewhere else.
    pub fn with_cache(root: &Path, cache: &Path) -> anyhow::Result<Self> {
        let mut t = Self::open(root)?;
        t.cache = Some(cache.to_path_buf());
        Ok(t)
    }

    /// The vault, reloaded from disk.
    fn vault(&self) -> Result<std::sync::MutexGuard<'_, Vault>, String> {
        let mut v = self.vault.lock().map_err(|e| e.to_string())?;
        v.reload()
            .map_err(|e| format!("reloading the vault: {e}"))?;
        Ok(v)
    }

    /// The vault's library, opened afresh (cheap; picks up a rebuilt index).
    fn library(&self, v: &Vault) -> Result<Library, String> {
        let path = v
            .config
            .library_path(&self.root)
            .ok_or("this vault has no library (no `library = …` in .tametable/config.toml)")?;
        match &self.cache {
            Some(c) => Library::open_with_cache(&path, c),
            None => Library::open(&path),
        }
        .map_err(|e| format!("{e:#}"))
    }

    pub fn vault_overview(&self) -> Result<Value, String> {
        let v = self.vault()?;
        let campaign = v.records.get(tametable_core::config::CAMPAIGN_ID);
        let records: Vec<Value> = v
            .records
            .values()
            .map(|r| {
                let mut o = json!({ "id": r.id, "kind": r.kind, "title": r.title, "path": r.path });
                if !r.aliases.is_empty() {
                    o["aliases"] = json!(r.aliases);
                }
                if let Some(p) = &r.parent {
                    o["parent"] = json!(p);
                }
                o
            })
            .collect();
        let library = self.library(&v).ok().map(|l| {
            json!({ "name": l.manifest.name, "books": l.manifest.books.len(), "indexed": l.indexed() })
        });
        Ok(json!({
            "root": self.root,
            "game": v.config.game,
            "campaign": campaign.map(|c| json!({ "title": c.title, "path": c.path })),
            "kinds": v.config.kinds.iter().map(|k| json!({
                "name": k.name, "dir": k.dir, "label": k.label, "ref_keys": k.refs,
                "fields": k.fields.iter().map(|f| &f.key).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
            "records": records,
            "library": library,
        }))
    }

    pub fn find_records(&self, query: &str, kind: Option<&str>) -> Result<Value, String> {
        let v = self.vault()?;
        let hits = find(&v, query, kind)?;
        Ok(json!(
            hits.iter()
                .take(30)
                .map(
                    |(_, r)| json!({ "id": r.id, "kind": r.kind, "title": r.title, "path": r.path })
                )
                .collect::<Vec<_>>()
        ))
    }

    pub fn get_record(&self, id: &str) -> Result<Value, String> {
        let v = self.vault()?;
        // A partial name ("Théano" for "Théano Papadopoulou") is fine when one
        // record matches it better than any other.
        let best = || match find(&v, id, None).ok()?.as_slice() {
            [(_, r)] => Some(r.id.clone()),
            [(a, r), (b, _), ..] if a < b => Some(r.id.clone()),
            _ => None,
        };
        let r = v
            .resolve(id)
            .or_else(|| best().and_then(|b| v.resolve(&b)))
            .ok_or_else(|| format!("no single record {id:?} (try find_records)"))?;
        let text = std::fs::read_to_string(self.root.join(&r.path)).map_err(|e| e.to_string())?;
        let body = match tametable_core::markdown::split_frontmatter(&text) {
            Some((_, _, start)) => &text[start..],
            None => text.as_str(),
        };
        let brief = |t: &str| match v.resolve(t) {
            Some(to) => json!({ "target": t, "id": to.id, "title": to.title, "kind": to.kind }),
            None => json!({ "target": t, "broken": true }),
        };
        let mut links: Vec<Value> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for l in &r.links {
            if tametable_core::markdown::book_target(&l.target).is_none() && seen.insert(&l.target)
            {
                links.push(brief(&l.target));
            }
        }
        Ok(json!({
            "id": r.id,
            "kind": r.kind,
            "title": r.title,
            "path": r.path,
            "aliases": r.aliases,
            "parent": r.parent,
            "fields": r.fields,
            "refs": r.refs.iter().map(|x| {
                let mut o = brief(&x.target);
                o["key"] = json!(x.key);
                if let Some(c) = &x.condition { o["condition"] = json!(c); }
                o
            }).collect::<Vec<_>>(),
            "links": links,
            "book_citations": r.book_links().map(|(b, loc)| json!({ "book": b, "loc": loc })).collect::<Vec<_>>(),
            "backlinks": v.backlinks(&r.id).iter().map(|b| json!({ "id": b.id, "title": b.title, "kind": b.kind })).collect::<Vec<_>>(),
            "children": r.children,
            "attachments": r.attachments,
            "body": body,
        }))
    }

    pub fn scene_graph(&self) -> Result<Value, String> {
        let v = self.vault()?;
        serde_json::to_value(v.scene_graph()).map_err(|e| e.to_string())
    }

    pub fn list_books(&self) -> Result<Value, String> {
        let v = self.vault()?;
        let l = self.library(&v)?;
        Ok(json!(
            l.books()
                .iter()
                .map(|b| json!({
                    "id": b.id, "title": b.title, "kind": b.kind,
                    "pages": b.stat.as_ref().map(|s| s.units),
                    "sections": b.stat.as_ref().map(|s| s.sections),
                }))
                .collect::<Vec<_>>()
        ))
    }

    pub fn book_toc(&self, book: &str) -> Result<Value, String> {
        let v = self.vault()?;
        let l = self.library(&v)?;
        l.book(book).map_err(|e| e.to_string())?;
        let sections = l.sections(book);
        Ok(json!({
            "toc": l.toc(book),
            "sections": sections.iter().map(|s| json!({
                "title": s.title, "start": s.start, "end": s.end, "summary": s.summary,
                "citation": tametable_library::citation(book, &s.start),
            })).collect::<Vec<_>>(),
        }))
    }

    pub fn search_books(&self, q: &SearchBooks) -> Result<Value, String> {
        let v = self.vault()?;
        let l = self.library(&v)?;
        let f = Filters {
            book: q.book.as_deref(),
            kind: q.kind.as_deref(),
            doctype: q.doctype.as_deref(),
        };
        let hits = l
            .search(&q.query, &f, q.limit.unwrap_or(10).clamp(1, 40))
            .map_err(|e| format!("{e:#}"))?;
        Ok(json!(
            hits.iter()
                .map(|h| {
                    let mut o = json!({
                        "type": h.doctype, "book": h.book, "book_title": h.book_title,
                        "loc": h.loc, "page": h.label, "snippet": h.snippet, "citation": h.citation,
                    });
                    if !h.title.is_empty() {
                        o["title"] = json!(h.title);
                    }
                    o
                })
                .collect::<Vec<_>>()
        ))
    }

    pub fn read_book(&self, book: &str, loc: &str, count: usize) -> Result<Value, String> {
        let v = self.vault()?;
        let l = self.library(&v)?;
        let b = l.book(book).map_err(|e| e.to_string())?.clone();
        let units = l
            .read(book, loc, count.clamp(1, 5))
            .map_err(|e| format!("{e:#}"))?;
        Ok(json!(
            units
                .iter()
                .map(|u| json!({
                    "loc": u.loc,
                    "page": tametable_library::units::loc_label(&b, &u.loc),
                    "citation": tametable_library::citation(book, &u.loc),
                    "text": u.text,
                    "source": u.method,
                }))
                .collect::<Vec<_>>()
        ))
    }

    pub fn lookup_entity(&self, name: &str) -> Result<Value, String> {
        let v = self.vault()?;
        let l = self.library(&v)?;
        let hits = l.entity(name);
        if hits.is_empty() {
            return Ok(json!({ "found": [], "hint": "no glossary entry; try search_books" }));
        }
        Ok(json!({ "found": hits }))
    }
}

// ------------------------------------------------------------ MCP wrapper

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct FindRecords {
    /// Words of the title, an alias or the id; accents and case ignored.
    pub query: String,
    /// Only this kind (scene, place, character, pc, faction, item, session, note, handout…).
    pub kind: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct RecordId {
    /// A record id (e.g. `theano`, `police/audition`), title or alias.
    pub id: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct BookId {
    /// A book id from list_books.
    pub book: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct SearchBooks {
    /// Words to find (French; accents, case and plurals ignored). Quote "a phrase".
    pub query: String,
    /// Only this book id.
    pub book: Option<String>,
    /// Only books of this kind: rules, lore, scenario or aid.
    pub kind: Option<String>,
    /// Only `unit` (book pages), `section` (section summaries) or `entity` (glossary).
    pub doctype: Option<String>,
    /// At most this many hits (default 10, max 40).
    pub limit: Option<usize>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ReadBook {
    /// A book id.
    pub book: String,
    /// The locator: a PDF page number (as in a citation `[[book:id#42]]`), or a section anchor.
    pub loc: String,
    /// How many consecutive pages (default 1, max 5).
    pub count: Option<usize>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct EntityName {
    /// A name from the books' glossary (character, place, faction, concept…).
    pub name: String,
}

pub struct Server {
    tools: std::sync::Arc<Tools>,
    tool_router: ToolRouter<Self>,
}

impl Clone for Server {
    fn clone(&self) -> Self {
        Server {
            tools: self.tools.clone(),
            tool_router: self.tool_router.clone(),
        }
    }
}

fn out(r: Result<Value, String>) -> Result<String, String> {
    r.map(|v| serde_json::to_string_pretty(&v).unwrap_or_default())
}

/// Run blocking tool code (file reads, tantivy) off the async runtime.
async fn run<F>(tools: &std::sync::Arc<Tools>, f: F) -> Result<String, String>
where
    F: FnOnce(&Tools) -> Result<Value, String> + Send + 'static,
{
    let t = tools.clone();
    out(tokio::task::spawn_blocking(move || f(&t))
        .await
        .map_err(|e| e.to_string())?)
}

#[tool_router]
impl Server {
    pub fn new(tools: Tools) -> Self {
        Server {
            tools: std::sync::Arc::new(tools),
            tool_router: Self::tool_router(),
        }
    }

    #[tool(
        description = "The campaign at a glance: game, kinds (with their folders and ref keys), every record (id, kind, title, aliases, path) and whether a library of books is available. Call it first."
    )]
    async fn vault_overview(&self) -> Result<String, String> {
        run(&self.tools, |t| t.vault_overview()).await
    }

    #[tool(description = "Find records by title, alias or id words (accents and case ignored).")]
    async fn find_records(&self, Parameters(p): Parameters<FindRecords>) -> Result<String, String> {
        run(&self.tools, move |t| {
            t.find_records(&p.query, p.kind.as_deref())
        })
        .await
    }

    #[tool(
        description = "A record with its frontmatter fields, body, resolved refs and links (target id, title, kind), book citations, backlinks (records linking to it) and sub-notes."
    )]
    async fn get_record(&self, Parameters(p): Parameters<RecordId>) -> Result<String, String> {
        run(&self.tools, move |t| t.get_record(&p.id)).await
    }

    #[tool(
        description = "The scene graph: scenes (id, title, act, status) and the `next` edges (a `condition` marks a conditional one) between them (the possible orders of play)."
    )]
    async fn scene_graph(&self) -> Result<String, String> {
        run(&self.tools, |t| t.scene_graph()).await
    }

    #[tool(
        description = "The books of the game's library: id, title, kind (rules, lore, scenario, aid), pages."
    )]
    async fn list_books(&self) -> Result<String, String> {
        run(&self.tools, |t| t.list_books()).await
    }

    #[tool(description = "A book's table of contents and section summaries, when they were built.")]
    async fn book_toc(&self, Parameters(p): Parameters<BookId>) -> Result<String, String> {
        run(&self.tools, move |t| t.book_toc(&p.book)).await
    }

    #[tool(
        description = "Full-text search over the books (French, stemmed). Each hit has a page, a snippet and a `citation` to quote. Read the page with read_book before relying on it."
    )]
    async fn search_books(&self, Parameters(p): Parameters<SearchBooks>) -> Result<String, String> {
        run(&self.tools, move |t| t.search_books(&p)).await
    }

    #[tool(
        description = "The text of one to five consecutive pages of a book, with their citations."
    )]
    async fn read_book(&self, Parameters(p): Parameters<ReadBook>) -> Result<String, String> {
        run(&self.tools, move |t| {
            t.read_book(&p.book, &p.loc, p.count.unwrap_or(1))
        })
        .await
    }

    #[tool(
        description = "Glossary entries of the books for a name or alias: type, short note and pages."
    )]
    async fn lookup_entity(&self, Parameters(p): Parameters<EntityName>) -> Result<String, String> {
        run(&self.tools, move |t| t.lookup_entity(&p.name)).await
    }
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for Server {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("tametable", env!("CARGO_PKG_VERSION")))
            .with_instructions(INSTRUCTIONS)
    }
}

/// Serve the vault at `root` over stdio until the client goes away.
pub async fn serve_stdio(root: &Path) -> anyhow::Result<()> {
    let server = Server::new(Tools::open(root)?);
    let running = server.serve(rmcp::transport::stdio()).await?;
    running.waiting().await?;
    Ok(())
}

/// Records whose title, aliases or id contain every word of `query` (folded),
/// best first: 0 = a name equals the query, 1 = a name starts with it, 2 = other.
fn find<'v>(
    v: &'v Vault,
    query: &str,
    kind: Option<&str>,
) -> Result<Vec<(u8, &'v tametable_core::Record)>, String> {
    let q = fold(query).split_whitespace().collect::<Vec<_>>().join(" ");
    if q.is_empty() {
        return Err("empty query".into());
    }
    let mut hits: Vec<_> = v
        .records
        .values()
        .filter(|r| kind.is_none_or(|k| r.kind == k))
        .filter_map(|r| {
            let names: Vec<String> = std::iter::once(&r.title)
                .chain(&r.aliases)
                .chain(std::iter::once(&r.id))
                .map(|n| fold(n))
                .collect();
            let all = names.join(" | ");
            if !q.split(' ').all(|t| all.contains(t)) {
                return None;
            }
            let rank = if names.contains(&q) {
                0
            } else if names.iter().any(|n| n.starts_with(&q)) {
                1
            } else {
                2
            };
            Some((rank, r))
        })
        .collect();
    hits.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.title.cmp(&b.1.title)));
    Ok(hits)
}
