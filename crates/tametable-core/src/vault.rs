//! The vault: scanning the imposed layout, the in-memory index, checks, and
//! file operations (create / write / rename / move / delete / attach).

use crate::config::{CAMPAIGN_ID, CONFIG_DIR, Config};
use crate::markdown::{self, Heading, Link};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

pub const CAMPAIGN_KIND: &str = "campaign";
/// Suffix of the temp files `atomic_write` renames into place.
pub const TMP_SUFFIX: &str = ".tametable-tmp";

/// The default persona of the chat assistant, written by [`Vault::init`].
const ASSISTANT: &str = "# Assistant\n\n\
<!-- Who Claude is when you chat about this campaign (SPC o c). It goes first in\n\
its system prompt; Tametable adds how to use the vault and the books. -->\n\n\
You are a curious, inquisitive and creative writing partner for this campaign.\n";

/// Where `delete` moves records: `<root>/.tametable/trash/`.
pub fn trash_dir(root: &Path) -> PathBuf {
    root.join(CONFIG_DIR).join("trash")
}

/// Whether `path` is one of `atomic_write`'s temp files.
pub fn is_temp_file(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|n| n.to_string_lossy().ends_with(TMP_SUFFIX))
}

#[derive(Debug, Clone, Serialize)]
pub struct Ref {
    pub key: String,
    pub target: String,
    pub condition: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Record {
    pub id: String,
    pub kind: String,
    /// Path relative to the vault root, `/`-separated.
    pub path: String,
    /// For sub-notes living in a companion folder.
    pub parent: Option<String>,
    pub title: String,
    pub aliases: Vec<String>,
    pub tags: Vec<String>,
    pub fields: serde_json::Map<String, serde_json::Value>,
    pub frontmatter_error: Option<String>,
    pub links: Vec<Link>,
    pub refs: Vec<Ref>,
    pub headings: Vec<Heading>,
    pub children: Vec<String>,
    /// Attachment paths relative to the vault root.
    pub attachments: Vec<String>,
    pub hash: String,
}

impl Record {
    /// Every link target to a record, unresolved: body wikilinks, then
    /// frontmatter refs. Book citations (`[[book:…]]`) are not records.
    pub fn targets(&self) -> impl Iterator<Item = &str> {
        self.links
            .iter()
            .map(|l| l.target.as_str())
            .filter(|t| crate::markdown::book_target(t).is_none())
            .chain(self.refs.iter().map(|r| r.target.as_str()))
    }

    /// Book citations in the body: `(book id, locator)`.
    pub fn book_links(&self) -> impl Iterator<Item = (&str, Option<&str>)> {
        self.links.iter().filter_map(|l| {
            crate::markdown::book_target(&l.target).map(|b| (b, l.heading.as_deref()))
        })
    }
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum Issue {
    /// `config.toml` stopped parsing; the last good config stays in use.
    ConfigError {
        error: String,
    },
    BrokenLink {
        from: String,
        target: String,
    },
    DuplicateId {
        id: String,
        paths: Vec<String>,
    },
    OutsideLayout {
        path: String,
    },
    OrphanFolder {
        path: String,
    },
    FrontmatterError {
        id: String,
        error: String,
    },
    Cycle {
        ids: Vec<String>,
    },
    IsolatedScene {
        id: String,
    },
    /// A `[[book:…#…]]` citation to a book or locator the library lacks.
    /// Reported by whoever has the library (server, CLI), not by `Vault`.
    BadBookRef {
        from: String,
        target: String,
    },
}

#[derive(Debug, Clone, Serialize)]
pub struct SceneNode {
    pub id: String,
    pub title: String,
    pub act: Option<serde_json::Value>,
    pub status: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SceneEdge {
    pub from: String,
    pub to: String,
    pub condition: Option<String>,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct SceneGraph {
    pub nodes: Vec<SceneNode>,
    pub edges: Vec<SceneEdge>,
}

/// A plain-text mention of a record (its title or an alias) that is not a
/// link, with the surrounding text of its line.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Mention {
    /// The record whose text mentions the target.
    pub from: String,
    /// Byte range of the mention in `from`'s file.
    pub start: usize,
    pub end: usize,
    /// 1-based line number.
    pub line: usize,
    pub before: String,
    pub text: String,
    pub after: String,
}

impl Mention {
    const CONTEXT: usize = 60;

    fn new(from: &str, file: &str, r: std::ops::Range<usize>) -> Self {
        let line_start = file[..r.start].rfind('\n').map_or(0, |i| i + 1);
        let line_end = file[r.end..].find('\n').map_or(file.len(), |i| r.end + i);
        let before: Vec<char> = file[line_start..r.start].trim_start().chars().collect();
        let before: String = before[before.len().saturating_sub(Self::CONTEXT)..]
            .iter()
            .collect();
        Mention {
            from: from.to_string(),
            start: r.start,
            end: r.end,
            line: file[..r.start].matches('\n').count() + 1,
            before,
            text: file[r.clone()].to_string(),
            after: file[r.end..line_end]
                .trim_end()
                .chars()
                .take(Self::CONTEXT)
                .collect(),
        }
    }
}

/// The names a record is mentioned by: its title and aliases, if at least 3
/// characters long (shorter ones match too much plain text).
fn mention_names(r: &Record) -> Vec<&str> {
    std::iter::once(&r.title)
        .chain(&r.aliases)
        .map(|s| s.trim())
        .filter(|s| s.chars().count() >= 3)
        .collect()
}

/// A link between two records, for the record graph: body wikilinks and
/// frontmatter refs alike, one edge per ordered pair, self-links dropped.
#[derive(Debug, Clone, Serialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct LinkEdge {
    pub from: String,
    pub to: String,
}

#[derive(Debug, thiserror::Error)]
pub enum VaultError {
    #[error("no record with id `{0}`")]
    NotFound(String),
    #[error("a record with id `{0}` already exists")]
    Exists(String),
    #[error("unknown kind `{0}`")]
    UnknownKind(String),
    #[error("invalid id `{0}`")]
    InvalidId(String),
    #[error("the file changed on disk")]
    Conflict { current: String, hash: String },
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, VaultError>;

#[derive(Debug, Clone)]
pub struct Vault {
    pub root: PathBuf,
    pub config: Config,
    /// Read-only outside this module: change records through the operations
    /// below, which reload the vault and keep `index` in step.
    pub records: BTreeMap<String, Record>,
    pub issues: Vec<Issue>,
    index: Index,
}

/// Lookup tables rebuilt by every reload, so that resolving a link and
/// listing backlinks don't scan the whole vault.
#[derive(Debug, Clone, Default)]
struct Index {
    /// Lowercased id → id. The first record in id order wins.
    ids: HashMap<String, String>,
    /// Lowercased title or alias → id. The first record in id order wins.
    names: HashMap<String, String>,
    /// Id → the ids of the records linking to it (body or refs), sorted.
    backlinks: HashMap<String, BTreeSet<String>>,
}

fn rel(root: &Path, p: &Path) -> String {
    p.strip_prefix(root)
        .unwrap_or(p)
        .to_string_lossy()
        .replace('\\', "/")
}

fn is_hidden(name: &str) -> bool {
    name.starts_with('.')
}

impl Vault {
    pub fn open(root: impl Into<PathBuf>) -> anyhow::Result<Self> {
        let root: PathBuf = root.into();
        let root = root.canonicalize()?;
        let config = Config::load(&root)?;
        let mut v = Vault {
            root,
            config,
            ..Vault::empty()
        };
        v.reload()?;
        Ok(v)
    }

    /// A placeholder for "no vault open yet": no root, no records. The server
    /// starts with it so the UI can offer to open or create a real one.
    pub fn empty() -> Self {
        Vault {
            root: PathBuf::new(),
            config: Config::default(),
            records: BTreeMap::new(),
            issues: vec![],
            index: Index::default(),
        }
    }

    /// Whether this is the `empty()` placeholder.
    pub fn is_placeholder(&self) -> bool {
        self.root.as_os_str().is_empty()
    }

    /// Create a vault: the config, one folder per kind, `campaign.md`, and the
    /// persona of the chat assistant (`.tametable/assistant.md`), which the GM
    /// rewrites. Files already there are kept.
    pub fn init(root: &Path, config: &Config) -> anyhow::Result<()> {
        std::fs::create_dir_all(root.join(CONFIG_DIR))?;
        std::fs::write(Config::path(root), config.to_toml())?;
        for k in &config.kinds {
            std::fs::create_dir_all(root.join(&k.dir))?;
        }
        let assistant = root.join(CONFIG_DIR).join("assistant.md");
        if !assistant.exists() {
            std::fs::write(assistant, ASSISTANT)?;
        }
        // the home record (`SPC h`), where the UI opens first
        let campaign = root.join(format!("{CAMPAIGN_ID}.md"));
        if !campaign.exists() {
            std::fs::write(campaign, new_record_text("Campaign", ""))?;
        }
        Ok(())
    }

    /// Rescan the whole vault from disk.
    pub fn reload(&mut self) -> std::io::Result<()> {
        let mut issues = vec![];
        match Config::load(&self.root) {
            Ok(c) => self.config = c,
            Err(e) => issues.push(Issue::ConfigError {
                error: format!("{e:#}"),
            }),
        }
        let mut records: BTreeMap<String, Record> = BTreeMap::new();
        // BTreeMap: duplicate ids are reported in a stable order
        let mut seen: BTreeMap<String, Vec<String>> = BTreeMap::new();

        let mut add = |rec: Record, records: &mut BTreeMap<String, Record>| {
            seen.entry(rec.id.clone())
                .or_default()
                .push(rec.path.clone());
            records.entry(rec.id.clone()).or_insert(rec);
        };

        let campaign = self.root.join(format!("{CAMPAIGN_ID}.md"));
        if campaign.is_file() {
            add(
                self.parse_file(&campaign, CAMPAIGN_ID, CAMPAIGN_KIND, None)?,
                &mut records,
            );
        }

        let kind_dirs: HashSet<&str> = self.config.kinds.iter().map(|k| k.dir.as_str()).collect();
        for entry in std::fs::read_dir(&self.root)? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().to_string();
            if is_hidden(&name)
                || name == format!("{CAMPAIGN_ID}.md")
                || kind_dirs.contains(name.as_str())
            {
                continue;
            }
            issues.push(Issue::OutsideLayout { path: name });
        }

        for kind in &self.config.kinds {
            let dir = self.root.join(&kind.dir);
            if !dir.is_dir() {
                continue;
            }
            let mut entries: Vec<_> = std::fs::read_dir(&dir)?.collect::<std::io::Result<_>>()?;
            entries.sort_by_key(|e| e.file_name());
            let mut top_ids = HashSet::new();
            for e in &entries {
                let p = e.path();
                let name = e.file_name().to_string_lossy().to_string();
                if is_hidden(&name) {
                    continue;
                }
                if p.is_file() {
                    if let Some(id) = name.strip_suffix(".md") {
                        top_ids.insert(id.to_string());
                        add(self.parse_file(&p, id, &kind.name, None)?, &mut records);
                    } else {
                        issues.push(Issue::OutsideLayout {
                            path: rel(&self.root, &p),
                        });
                    }
                }
            }
            for e in &entries {
                let p = e.path();
                let name = e.file_name().to_string_lossy().to_string();
                if !p.is_dir() || is_hidden(&name) {
                    continue;
                }
                if !top_ids.contains(&name) {
                    issues.push(Issue::OrphanFolder {
                        path: rel(&self.root, &p),
                    });
                    continue;
                }
                let mut children = vec![];
                let mut attachments = vec![];
                for f in walkdir::WalkDir::new(&p)
                    .sort_by_file_name()
                    .into_iter()
                    .filter_map(|x| x.ok())
                {
                    let fp = f.path();
                    let fname = f.file_name().to_string_lossy();
                    if !f.file_type().is_file() || is_hidden(&fname) {
                        continue;
                    }
                    let sub = rel(&p, fp);
                    match sub.strip_suffix(".md") {
                        Some(stem) => {
                            let id = format!("{name}/{stem}");
                            children.push(id.clone());
                            add(
                                self.parse_file(fp, &id, &kind.name, Some(&name))?,
                                &mut records,
                            );
                        }
                        None => attachments.push(rel(&self.root, fp)),
                    }
                }
                if let Some(parent) = records.get_mut(&name)
                    && parent.kind == kind.name
                {
                    parent.children = children;
                    parent.attachments = attachments;
                }
            }
        }

        for (id, paths) in seen {
            if paths.len() > 1 {
                issues.push(Issue::DuplicateId { id, paths });
            }
        }
        self.records = records;
        self.issues = issues;
        self.build_index();
        self.check_links_and_graph();
        Ok(())
    }

    fn build_index(&mut self) {
        let mut index = Index::default();
        for r in self.records.values() {
            index
                .ids
                .entry(r.id.to_lowercase())
                .or_insert_with(|| r.id.clone());
            for name in std::iter::once(&r.title).chain(&r.aliases) {
                index
                    .names
                    .entry(name.to_lowercase())
                    .or_insert_with(|| r.id.clone());
            }
        }
        self.index = index;
        // backlinks need resolution, hence the names above first
        let mut backlinks: HashMap<String, BTreeSet<String>> = HashMap::new();
        for r in self.records.values() {
            for t in r.targets() {
                if let Some(to) = self.resolve(t).filter(|to| to.id != r.id) {
                    backlinks
                        .entry(to.id.clone())
                        .or_default()
                        .insert(r.id.clone());
                }
            }
        }
        self.index.backlinks = backlinks;
    }

    fn parse_file(
        &self,
        path: &Path,
        id: &str,
        kind: &str,
        parent: Option<&str>,
    ) -> std::io::Result<Record> {
        let text = std::fs::read_to_string(path)?;
        Ok(self.parse_text(&text, rel(&self.root, path), id, kind, parent))
    }

    pub fn parse_text(
        &self,
        text: &str,
        path: String,
        id: &str,
        kind: &str,
        parent: Option<&str>,
    ) -> Record {
        let mut fields = serde_json::Map::new();
        let mut frontmatter_error = None;
        if let Some((yaml, _, _)) = markdown::split_frontmatter(text)
            && !yaml.trim().is_empty()
        {
            match serde_norway::from_str::<serde_json::Value>(yaml) {
                Ok(serde_json::Value::Object(m)) => fields = m,
                Ok(serde_json::Value::Null) => {}
                Ok(_) => frontmatter_error = Some("frontmatter is not a mapping".into()),
                Err(e) => frontmatter_error = Some(e.to_string()),
            }
        }
        let strs = |v: Option<&serde_json::Value>| -> Vec<String> {
            match v {
                Some(serde_json::Value::String(s)) => vec![s.clone()],
                Some(serde_json::Value::Array(a)) => a
                    .iter()
                    .filter_map(|x| x.as_str().map(String::from))
                    .collect(),
                _ => vec![],
            }
        };
        let (links, headings) = markdown::links_and_headings(text);
        let title = fields
            .get("title")
            .and_then(|v| v.as_str())
            .map(String::from)
            .or_else(|| {
                headings
                    .iter()
                    .find(|h| h.level == 1)
                    .map(|h| h.text.clone())
            })
            .unwrap_or_else(|| id.rsplit('/').next().unwrap_or(id).to_string());

        let mut refs = vec![];
        if let Some(k) = self.config.kind(kind) {
            for key in &k.refs {
                let mut push = |v: &serde_json::Value| match v {
                    serde_json::Value::String(s) => {
                        if let Some(t) = markdown::ref_id(s) {
                            refs.push(Ref {
                                key: key.clone(),
                                target: t,
                                condition: None,
                            });
                        }
                    }
                    serde_json::Value::Object(o) => {
                        if let Some(t) = o
                            .get("to")
                            .and_then(|x| x.as_str())
                            .and_then(markdown::ref_id)
                        {
                            let condition = o.get("if").and_then(|x| x.as_str()).map(String::from);
                            refs.push(Ref {
                                key: key.clone(),
                                target: t,
                                condition,
                            });
                        }
                    }
                    _ => {}
                };
                match fields.get(key) {
                    Some(serde_json::Value::Array(a)) => a.iter().for_each(&mut push),
                    Some(v) => push(v),
                    None => {}
                }
            }
        }

        Record {
            id: id.to_string(),
            kind: kind.to_string(),
            path,
            parent: parent.map(String::from),
            title,
            aliases: strs(fields.get("aliases")),
            tags: strs(fields.get("tags")),
            frontmatter_error,
            links,
            refs,
            headings,
            children: vec![],
            attachments: vec![],
            hash: markdown::content_hash(text),
            fields,
        }
    }

    /// Resolve a link target: exact id, then case-insensitive id, then
    /// title or alias (case-insensitive). Sub-note targets `p/x` resolve too.
    pub fn resolve(&self, target: &str) -> Option<&Record> {
        if let Some(r) = self.records.get(target) {
            return Some(r);
        }
        let lower = target.to_lowercase();
        let id = self
            .index
            .ids
            .get(&lower)
            .or_else(|| self.index.names.get(&lower))?;
        self.records.get(id)
    }

    /// Records linking to `id` (through the body or frontmatter refs), in id
    /// order.
    pub fn backlinks(&self, id: &str) -> Vec<&Record> {
        self.index
            .backlinks
            .get(id)
            .into_iter()
            .flatten()
            .filter_map(|from| self.records.get(from))
            .collect()
    }

    /// Plain-text mentions of `id` (title or alias) in records that don't
    /// link to it yet, in id order. A record that already links once is left
    /// out: only the first mention needs a link.
    pub fn unlinked_mentions(&self, id: &str) -> Result<Vec<Mention>> {
        let target = self.get(id)?;
        let names = mention_names(target);
        if names.is_empty() {
            return Ok(vec![]);
        }
        let linking = self.index.backlinks.get(id);
        let mut out = vec![];
        for r in self.records.values() {
            if r.id == id || linking.is_some_and(|l| l.contains(&r.id)) {
                continue;
            }
            let Ok(text) = self.read(&r.id) else { continue };
            out.extend(
                markdown::mentions(&text, &names)
                    .into_iter()
                    .map(|m| Mention::new(&r.id, &text, m)),
            );
        }
        Ok(out)
    }

    /// Turn the mention of `target` at `start..end` of `from` into a link:
    /// `[[id]]` if the text is the title, else `[[id|text]]`. Fails with
    /// `Conflict` if that text is no longer a mention there.
    pub fn link_mention(
        &mut self,
        from: &str,
        target: &str,
        start: usize,
        end: usize,
    ) -> Result<String> {
        let t = self.get(target)?;
        let (tid, title) = (t.id.clone(), t.title.clone());
        let names = mention_names(t);
        let text = self.read(from)?;
        if !markdown::mentions(&text, &names).contains(&(start..end)) {
            return Err(VaultError::Conflict {
                hash: markdown::content_hash(&text),
                current: text,
            });
        }
        let shown = &text[start..end];
        let link = if shown == title {
            format!("[[{tid}]]")
        } else {
            format!("[[{tid}|{shown}]]")
        };
        let new = format!("{}{link}{}", &text[..start], &text[end..]);
        self.write(from, &new, None)
    }

    pub fn scene_graph(&self) -> SceneGraph {
        let scenes: Vec<&Record> = self
            .records
            .values()
            .filter(|r| r.kind == "scene" && r.parent.is_none())
            .collect();
        let ids: HashSet<&str> = scenes.iter().map(|r| r.id.as_str()).collect();
        let mut g = SceneGraph::default();
        for r in &scenes {
            g.nodes.push(SceneNode {
                id: r.id.clone(),
                title: r.title.clone(),
                act: r.fields.get("act").cloned(),
                status: r
                    .fields
                    .get("status")
                    .and_then(|s| s.as_str())
                    .map(String::from),
            });
            for x in r.refs.iter().filter(|x| x.key == "next") {
                if let Some(t) = self
                    .resolve(&x.target)
                    .filter(|t| ids.contains(t.id.as_str()))
                {
                    g.edges.push(SceneEdge {
                        from: r.id.clone(),
                        to: t.id.clone(),
                        condition: x.condition.clone(),
                    });
                }
            }
        }
        g
    }

    /// Every resolved link between records, sorted, without duplicates.
    pub fn link_graph(&self) -> Vec<LinkEdge> {
        let mut edges: Vec<LinkEdge> = self
            .records
            .values()
            .flat_map(|r| {
                r.targets()
                    .filter_map(|t| self.resolve(t))
                    .filter(|t| t.id != r.id)
                    .map(|t| LinkEdge {
                        from: r.id.clone(),
                        to: t.id.clone(),
                    })
            })
            .collect();
        edges.sort();
        edges.dedup();
        edges
    }

    fn check_links_and_graph(&mut self) {
        let mut issues = vec![];
        for r in self.records.values() {
            if let Some(e) = &r.frontmatter_error {
                issues.push(Issue::FrontmatterError {
                    id: r.id.clone(),
                    error: e.clone(),
                });
            }
            let mut reported = HashSet::new();
            for t in r.targets() {
                if self.resolve(t).is_none() && reported.insert(t) {
                    issues.push(Issue::BrokenLink {
                        from: r.id.clone(),
                        target: t.to_string(),
                    });
                }
            }
        }
        let g = self.scene_graph();
        let mut pg = petgraph::graph::DiGraph::<&str, ()>::new();
        let idx: HashMap<&str, _> = g
            .nodes
            .iter()
            .map(|n| (n.id.as_str(), pg.add_node(n.id.as_str())))
            .collect();
        for e in &g.edges {
            pg.add_edge(idx[e.from.as_str()], idx[e.to.as_str()], ());
        }
        for scc in petgraph::algo::tarjan_scc(&pg) {
            let self_loop = scc.len() == 1 && pg.contains_edge(scc[0], scc[0]);
            if scc.len() > 1 || self_loop {
                let mut ids: Vec<String> = scc.iter().map(|i| pg[*i].to_string()).collect();
                ids.sort();
                issues.push(Issue::Cycle { ids });
            }
        }
        if g.nodes.len() > 1 {
            let linked: HashSet<&str> = g
                .edges
                .iter()
                .flat_map(|e| [e.from.as_str(), e.to.as_str()])
                .collect();
            for n in &g.nodes {
                if !linked.contains(n.id.as_str()) {
                    issues.push(Issue::IsolatedScene { id: n.id.clone() });
                }
            }
        }
        self.issues.extend(issues);
    }

    // ---------------------------------------------------------------- paths

    fn kind_dir(&self, kind: &str) -> Result<PathBuf> {
        self.config
            .kind(kind)
            .map(|k| self.root.join(&k.dir))
            .ok_or_else(|| VaultError::UnknownKind(kind.into()))
    }

    pub fn get(&self, id: &str) -> Result<&Record> {
        self.records
            .get(id)
            .ok_or_else(|| VaultError::NotFound(id.into()))
    }

    pub fn abs_path(&self, id: &str) -> Result<PathBuf> {
        Ok(self.root.join(&self.get(id)?.path))
    }

    /// Companion folder of a record (the parent's, for sub-notes).
    pub fn companion_dir(&self, id: &str) -> Result<PathBuf> {
        let r = self.get(id)?;
        let top = r.parent.as_deref().unwrap_or(&r.id);
        if r.kind == CAMPAIGN_KIND {
            return Ok(self.root.join(CAMPAIGN_ID));
        }
        Ok(self.kind_dir(&r.kind)?.join(top))
    }

    pub fn read(&self, id: &str) -> Result<String> {
        Ok(std::fs::read_to_string(self.abs_path(id)?)?)
    }

    fn unique_id(&self, base: &str) -> String {
        let taken = |s: &str| self.records.contains_key(s);
        if !taken(base) {
            return base.to_string();
        }
        (2..)
            .map(|n| format!("{base}-{n}"))
            .find(|c| !taken(c))
            .unwrap()
    }

    // ----------------------------------------------------------- operations

    /// Create a record of `kind` titled `title`; returns its id. Without a
    /// `body`, the kind's template ([`Vault::template_path`]) gives the file,
    /// if there is one.
    pub fn create(&mut self, kind: &str, title: &str, body: Option<&str>) -> Result<String> {
        let dir = self.kind_dir(kind)?;
        let id = self.unique_id(&markdown::slugify(title));
        let template = match body {
            Some(_) => None,
            None => std::fs::read_to_string(self.template_path(kind)).ok(),
        };
        let text = match template {
            Some(t) => fill_template(&t, title, &today()),
            None => new_record_text(title, body.unwrap_or("")),
        };
        self.create_file(&dir, id, &text)
    }

    /// Create a sub-note in `parent`'s companion folder; returns its id.
    /// Templates are for top-level records: sub-notes start empty.
    pub fn create_child(
        &mut self,
        parent: &str,
        title: &str,
        body: Option<&str>,
    ) -> Result<String> {
        let p = self.get(parent)?;
        let top = p.parent.as_deref().unwrap_or(&p.id);
        let id = self.unique_id(&format!("{top}/{}", markdown::slugify(title)));
        let dir = self.companion_dir(parent)?;
        self.create_file(&dir, id, &new_record_text(title, body.unwrap_or("")))
    }

    /// The template of new records of `kind`: `.tametable/templates/<kind>.md`.
    pub fn template_path(&self, kind: &str) -> PathBuf {
        self.root
            .join(CONFIG_DIR)
            .join("templates")
            .join(format!("{kind}.md"))
    }

    /// Write a new record file for `id` (its last segment names the file)
    /// in `dir`, then reload.
    fn create_file(&mut self, dir: &Path, id: String, text: &str) -> Result<String> {
        let stem = id.rsplit('/').next().unwrap_or(&id);
        let path = dir.join(format!("{stem}.md"));
        if path.exists() {
            return Err(VaultError::Exists(id));
        }
        std::fs::create_dir_all(dir)?;
        atomic_write(&path, text)?;
        self.reload()?;
        Ok(id)
    }

    /// Overwrite a record's text, if it is still at `base_hash` on disk.
    pub fn write(&mut self, id: &str, text: &str, base_hash: Option<&str>) -> Result<String> {
        let path = self.abs_path(id)?;
        let current = std::fs::read_to_string(&path)?;
        let current_hash = markdown::content_hash(&current);
        if let Some(b) = base_hash
            && b != current_hash
        {
            return Err(VaultError::Conflict {
                current,
                hash: current_hash,
            });
        }
        atomic_write(&path, text)?;
        self.reload()?;
        Ok(markdown::content_hash(text))
    }

    /// Set or remove one frontmatter key in place.
    pub fn set_field(
        &mut self,
        id: &str,
        key: &str,
        value: Option<&serde_json::Value>,
    ) -> Result<String> {
        let text = self.read(id)?;
        let new = markdown::set_frontmatter_key(&text, key, value);
        self.write(id, &new, None)
    }

    /// Change a record's id, moving its file and companion folder and
    /// rewriting every reference in the vault. Returns the new id (slugified)
    /// and the number of rewrites.
    pub fn rename(&mut self, id: &str, new_id: &str) -> Result<(String, usize)> {
        let r = self.get(id)?.clone();
        if r.kind == CAMPAIGN_KIND {
            return Err(VaultError::InvalidId(id.into()));
        }
        let new_id = match &r.parent {
            Some(p) => format!(
                "{p}/{}",
                markdown::slugify(new_id.rsplit('/').next().unwrap_or(new_id))
            ),
            None => markdown::slugify(new_id),
        };
        if new_id == id {
            return Ok((new_id, 0));
        }
        if self.records.contains_key(&new_id) {
            return Err(VaultError::Exists(new_id));
        }
        let old_path = self.root.join(&r.path);
        let new_name = format!("{}.md", new_id.rsplit('/').next().unwrap());
        std::fs::rename(&old_path, old_path.with_file_name(new_name))?;
        if r.parent.is_none() {
            let dir = self.kind_dir(&r.kind)?;
            if dir.join(id).is_dir() {
                std::fs::rename(dir.join(id), dir.join(&new_id))?;
            }
        }
        let keys = self.config.all_ref_keys();
        let mut count = 0;
        self.reload()?;
        for rec in self.records.values() {
            let p = self.root.join(&rec.path);
            let text = std::fs::read_to_string(&p)?;
            // every reference rewrite_refs would find spells the old id
            if !text.contains(id) {
                continue;
            }
            let (new, n) = markdown::rewrite_refs(&text, id, &new_id, &keys);
            if n > 0 {
                atomic_write(&p, &new)?;
                count += n;
            }
        }
        self.reload()?;
        Ok((new_id, count))
    }

    /// Move a top-level record (and its companion folder) to another kind.
    pub fn move_kind(&mut self, id: &str, kind: &str) -> Result<()> {
        let r = self.get(id)?.clone();
        if r.parent.is_some() || r.kind == CAMPAIGN_KIND {
            return Err(VaultError::InvalidId(id.into()));
        }
        let from = self.kind_dir(&r.kind)?;
        let to = self.kind_dir(kind)?;
        if r.kind == kind {
            return Ok(());
        }
        // `rename` would silently replace a file there (a duplicate id)
        if to.join(format!("{id}.md")).exists() || to.join(id).exists() {
            return Err(VaultError::Exists(id.into()));
        }
        std::fs::create_dir_all(&to)?;
        std::fs::rename(from.join(format!("{id}.md")), to.join(format!("{id}.md")))?;
        if from.join(id).is_dir() {
            std::fs::rename(from.join(id), to.join(id))?;
        }
        self.reload()?;
        Ok(())
    }

    /// Move a record (and its companion folder) into `.tametable/trash/<unix
    /// time>/` (`<unix time>-2/`… when that folder exists).
    pub fn delete(&mut self, id: &str) -> Result<()> {
        let r = self.get(id)?.clone();
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        // one folder per delete: a second delete within the same second must
        // not overwrite the first one's files
        let base = trash_dir(&self.root);
        let trash = std::iter::once(stamp.to_string())
            .chain((2..).map(|n| format!("{stamp}-{n}")))
            .map(|name| base.join(name))
            .find(|p| !p.exists())
            .expect("an unused name");
        let src = self.root.join(&r.path);
        let dst = trash.join(&r.path);
        std::fs::create_dir_all(dst.parent().unwrap())?;
        std::fs::rename(&src, &dst)?;
        if r.parent.is_none() && r.kind != CAMPAIGN_KIND {
            let comp = self.kind_dir(&r.kind)?.join(id);
            if comp.is_dir() {
                std::fs::rename(&comp, trash.join(rel(&self.root, &comp)))?;
            }
        }
        self.reload()?;
        Ok(())
    }

    /// Store a file in the record's companion folder; returns its vault path.
    pub fn attach(&mut self, id: &str, filename: &str, bytes: &[u8]) -> Result<String> {
        let dir = self.companion_dir(id)?;
        std::fs::create_dir_all(&dir)?;
        let name = sanitize_filename(filename);
        let (stem, ext) = match name.rsplit_once('.') {
            Some((s, e)) if !s.is_empty() => (s.to_string(), format!(".{e}")),
            _ => (name.clone(), String::new()),
        };
        let mut path = dir.join(&name);
        let mut n = 2;
        while path.exists() {
            path = dir.join(format!("{stem}-{n}{ext}"));
            n += 1;
        }
        atomic_write_bytes(&path, bytes)?;
        self.reload()?;
        Ok(rel(&self.root, &path))
    }
}

/// The file of a new record: its title in the frontmatter, then `body`.
fn new_record_text(title: &str, body: &str) -> String {
    let title_json = serde_json::to_string(title).expect("a string serializes");
    format!("---\ntitle: {title_json}\n---\n\n{body}")
}

/// Today's local date, `YYYY-MM-DD`.
fn today() -> String {
    jiff::ZonedDateTime::now().date().to_string()
}

/// A new record from a template: `{{title}}` and `{{date}}` are replaced
/// in the body, and the frontmatter's `title` is set (the template's other
/// keys are kept as written). A template without frontmatter gets one.
pub fn fill_template(template: &str, title: &str, date: &str) -> String {
    let text = template.replace("{{date}}", date);
    let title_json = serde_json::Value::from(title);
    match markdown::split_frontmatter(&text) {
        Some((_, _, body_start)) => {
            // in the frontmatter, the title goes through set_frontmatter_key,
            // which quotes it; elsewhere it is plain text
            let (head, body) = text.split_at(body_start);
            let head = markdown::set_frontmatter_key(head, "title", Some(&title_json));
            format!("{head}{}", body.replace("{{title}}", title))
        }
        None => new_record_text(title, &text.replace("{{title}}", title)),
    }
}

fn sanitize_filename(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let s: String = base
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '/' | '\\' | ':') {
                '_'
            } else {
                c
            }
        })
        .collect();
    let s = s.trim().trim_start_matches('.').to_string();
    if s.is_empty() { "file".into() } else { s }
}

pub fn atomic_write(path: &Path, text: &str) -> std::io::Result<()> {
    atomic_write_bytes(path, text.as_bytes())
}

pub fn atomic_write_bytes(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let tmp = path.with_file_name(format!(".{name}{TMP_SUFFIX}"));
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)
}
