//! One-shot import of an Org-mode campaign folder into a new vault.
//!
//! The source folder is only read. Org files are converted with pandoc;
//! `[[file:…]]` links are mapped to `[[record-id]]` wikilinks or to relative
//! links to copied attachments.
//!
//! Source conventions recognized (anything else becomes a note):
//! - `campagne.org` / `campaign.org` → `campaign.md`
//! - `journal.org` → `notes/journal.md`, its `Séance N` headings → `sessions/`
//! - `persos/<name>/` → `characters/<name>.md`
//! - `pjs/<name>/` → `pcs/<name>.md`
//! - `scenes/acteN/K. name/` → `scenes/<name>.md` (act N, order K); scenes of
//!   order K lead to every scene of the next order in the same act
//! - unnumbered folders in an act → `places/`
//! - `handouts/<file>` → `handouts/<name>.md` with the file attached

use anyhow::{Context, bail};
use regex::Regex;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use tametable_core::markdown::slugify;
use tametable_core::{Config, Vault};

enum Source {
    None,
    Org(PathBuf),
    OrgText { text: String, origin: PathBuf },
    Md(PathBuf),
}

struct Planned {
    id: String,
    kind: String,
    vault_path: String,
    title: String,
    fields: Vec<(String, Value)>,
    source: Source,
    appendix: String,
}

#[derive(Clone)]
enum Target {
    Record(String),
    Attachment(String),
}

#[derive(Default)]
struct Plan {
    records: Vec<Planned>,
    attachments: Vec<(PathBuf, String)>,
    map: HashMap<PathBuf, Target>,
    ids: HashSet<String>,
    warnings: Vec<String>,
}

const GENERIC_TITLES: &[&str] = &[
    "data",
    "desc",
    "description",
    "notes",
    "overview",
    "index",
    "readme",
];
const MAIN_FILES: &[&str] = &[
    "desc.org",
    "data.org",
    "notes.org",
    "index.org",
    "readme.org",
];
const IMAGE_EXTS: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "svg", "bmp"];

fn is_hidden(p: &Path) -> bool {
    p.file_name()
        .is_some_and(|n| n.to_string_lossy().starts_with('.'))
}

fn canon(p: &Path) -> PathBuf {
    p.canonicalize().unwrap_or_else(|_| p.to_path_buf())
}

fn ext(p: &Path) -> String {
    p.extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

fn stem(p: &Path) -> String {
    p.file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default()
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

fn org_title(text: &str) -> Option<String> {
    text.lines().find_map(|l| {
        let l = l.trim();
        let rest = l
            .get(..8)
            .filter(|p| p.eq_ignore_ascii_case("#+title:"))
            .map(|_| &l[8..])?;
        let t = rest.trim();
        (!t.is_empty() && !GENERIC_TITLES.contains(&t.to_lowercase().as_str()))
            .then(|| t.to_string())
    })
}

fn md_title(text: &str) -> Option<String> {
    text.lines()
        .find_map(|l| l.strip_prefix("# ").map(|t| t.trim().to_string()))
}

fn sorted_entries(dir: &Path) -> anyhow::Result<Vec<PathBuf>> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| !is_hidden(p))
        .collect();
    v.sort();
    Ok(v)
}

/// `to` relative to directory `from_dir`, both `/`-separated vault paths.
fn relpath(from_dir: &str, to: &str) -> String {
    let a: Vec<&str> = from_dir.split('/').filter(|s| !s.is_empty()).collect();
    let b: Vec<&str> = to.split('/').filter(|s| !s.is_empty()).collect();
    let common = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let mut parts: Vec<&str> = std::iter::repeat_n("..", a.len() - common).collect();
    parts.extend(&b[common..]);
    parts.join("/")
}

fn parent_dir(vault_path: &str) -> &str {
    vault_path.rsplit_once('/').map(|(d, _)| d).unwrap_or("")
}

impl Plan {
    fn unique(&mut self, base: &str) -> String {
        let mut id = base.to_string();
        let mut n = 2;
        while self.ids.contains(&id) {
            id = format!("{base}-{n}");
            n += 1;
        }
        self.ids.insert(id.clone());
        id
    }

    fn title_of(&self, path: &Path, fallback: &str) -> String {
        let text = std::fs::read_to_string(path).unwrap_or_default();
        match ext(path).as_str() {
            "org" => org_title(&text),
            "md" => md_title(&text),
            _ => None,
        }
        .unwrap_or_else(|| capitalize(fallback))
    }

    fn add(&mut self, p: Planned, src: Option<&Path>) {
        if let Some(s) = src {
            self.map.insert(canon(s), Target::Record(p.id.clone()));
        }
        self.records.push(p);
    }

    fn attach(&mut self, src: &Path, vault_path: String) {
        self.map
            .insert(canon(src), Target::Attachment(vault_path.clone()));
        self.attachments.push((src.to_path_buf(), vault_path));
    }

    fn source_for(path: &Path) -> Source {
        match ext(path).as_str() {
            "org" => Source::Org(path.to_path_buf()),
            "md" => Source::Md(path.to_path_buf()),
            _ => Source::None,
        }
    }

    /// A record backed by a whole source folder: a main file becomes its
    /// body, other text files become sub-notes, the rest attachments.
    fn folder_record(
        &mut self,
        dir: &Path,
        kind: &str,
        kind_dir: &str,
        base_id: &str,
        fallback_title: &str,
        fields: Vec<(String, Value)>,
    ) -> anyhow::Result<String> {
        let id = self.unique(base_id);
        let main = MAIN_FILES.iter().map(|m| dir.join(m)).find(|p| p.is_file());
        let title = match &main {
            Some(m) => self.title_of(m, fallback_title),
            None => capitalize(fallback_title),
        };
        let source = main
            .as_deref()
            .map(Plan::source_for)
            .unwrap_or(Source::None);
        self.add(
            Planned {
                id: id.clone(),
                kind: kind.into(),
                vault_path: format!("{kind_dir}/{id}.md"),
                title,
                fields,
                source,
                appendix: String::new(),
            },
            main.as_deref(),
        );
        // the folder itself links to the record
        self.map.insert(canon(dir), Target::Record(id.clone()));

        for e in walkdir::WalkDir::new(dir)
            .sort_by_file_name()
            .into_iter()
            .filter_entry(|e| !is_hidden(e.path()))
            .filter_map(|e| e.ok())
        {
            let p = e.path();
            if !e.file_type().is_file() || Some(p) == main.as_deref() {
                continue;
            }
            let rel = p.strip_prefix(dir)?.to_string_lossy().replace('\\', "/");
            let rel_dir = parent_dir(&rel);
            if matches!(ext(p).as_str(), "org" | "md") {
                let sub_stem = slugify(&stem(p));
                let sub_rel = if rel_dir.is_empty() {
                    sub_stem
                } else {
                    format!("{rel_dir}/{sub_stem}")
                };
                let sub_id = self.unique(&format!("{id}/{sub_rel}"));
                let title = self.title_of(p, &stem(p).replace('_', " "));
                let file_rel = sub_id.strip_prefix(&format!("{id}/")).unwrap().to_string();
                self.add(
                    Planned {
                        id: sub_id,
                        kind: kind.into(),
                        vault_path: format!("{kind_dir}/{id}/{file_rel}.md"),
                        title,
                        fields: vec![],
                        source: Plan::source_for(p),
                        appendix: String::new(),
                    },
                    Some(p),
                );
            } else {
                self.attach(p, format!("{kind_dir}/{id}/{rel}"));
            }
        }
        Ok(id)
    }

    fn file_record(&mut self, path: &Path, kind: &str, kind_dir: &str, base_id: &str) {
        let id = self.unique(base_id);
        let title = self.title_of(path, &stem(path).replace('_', " "));
        self.add(
            Planned {
                id: id.clone(),
                kind: kind.into(),
                vault_path: format!("{kind_dir}/{id}.md"),
                title,
                fields: vec![],
                source: Plan::source_for(path),
                appendix: String::new(),
            },
            Some(path),
        );
    }
}

/// Split `journal.org`: level-2 `Séance N` headings become sessions; the rest
/// stays a note. Returns (rest, [(number, title, body)]).
fn split_journal(text: &str) -> (String, Vec<(u32, String, String)>) {
    let heading = Regex::new(r"^(\*+)\s+(.*)$").unwrap();
    let seance = Regex::new(r"(?i)^s[ée]ance\s+(\d+)").unwrap();
    let mut rest = String::new();
    let mut sessions: Vec<(u32, String, String)> = vec![];
    let mut current: Option<usize> = None; // level of the séance heading
    for line in text.split_inclusive('\n') {
        let h = heading.captures(line.trim_end());
        if let Some(c) = &h {
            let level = c[1].len();
            if let Some(l) = current
                && level <= l
            {
                current = None;
            }
            if current.is_none()
                && let Some(s) = seance.captures(c[2].trim())
            {
                sessions.push((
                    s[1].parse().unwrap_or(0),
                    c[2].trim().to_string(),
                    String::new(),
                ));
                current = Some(level);
                continue;
            }
        }
        match (current, &h) {
            (Some(l), Some(c)) => {
                let level = c[1].len().saturating_sub(l).max(1);
                sessions.last_mut().unwrap().2.push_str(&format!(
                    "{} {}\n",
                    "*".repeat(level),
                    &c[2]
                ));
            }
            (Some(_), None) => sessions.last_mut().unwrap().2.push_str(line),
            (None, _) => rest.push_str(line),
        }
    }
    // drop headings left empty by the extraction (e.g. `* Log`)
    let lines: Vec<&str> = rest.split_inclusive('\n').collect();
    let mut cleaned = String::new();
    for (i, l) in lines.iter().enumerate() {
        if let Some(c) = heading.captures(l.trim_end()) {
            let level = c[1].len();
            let next_content = lines[i + 1..].iter().find(|x| !x.trim().is_empty());
            let empty = match next_content {
                None => true,
                Some(n) => heading
                    .captures(n.trim_end())
                    .is_some_and(|nc| nc[1].len() <= level),
            };
            if empty {
                continue;
            }
        }
        cleaned.push_str(l);
    }
    (cleaned, sessions)
}

fn pandoc_org_to_gfm(text: &str) -> anyhow::Result<String> {
    let mut child = Command::new("pandoc")
        .args(["-f", "org", "-t", "gfm", "--wrap=preserve"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("running pandoc (is it installed?)")?;
    {
        use std::io::Write;
        child.stdin.take().unwrap().write_all(text.as_bytes())?;
    }
    let out = child.wait_with_output()?;
    if !out.status.success() {
        bail!("pandoc failed: {}", String::from_utf8_lossy(&out.stderr));
    }
    Ok(String::from_utf8(out.stdout)?)
}

/// Replace org links with placeholders resolved against the plan, convert
/// with pandoc, then put the final Markdown links in.
fn convert_org(
    text: &str,
    origin: &Path,
    vault_path: &str,
    plan: &Plan,
    warnings: &mut Vec<String>,
) -> anyhow::Result<String> {
    let link = Regex::new(r"\[\[([^\[\]]+)\](?:\[([^\[\]]+)\])?\]").unwrap();
    let base = origin.parent().unwrap_or(Path::new("."));
    let here = parent_dir(vault_path);
    let mut repl: Vec<String> = vec![];
    let replaced = link.replace_all(text, |c: &regex::Captures| {
        let raw = c[1].trim();
        let desc = c.get(2).map(|m| m.as_str().trim().to_string());
        if raw.contains("://")
            || raw.starts_with("mailto:")
            || raw.starts_with("id:")
            || raw.starts_with('*')
        {
            return c[0].to_string();
        }
        let target = raw.strip_prefix("file:").unwrap_or(raw);
        let target = target.split("::").next().unwrap_or(target);
        let path = canon(&base.join(target));
        let out = match plan.map.get(&path) {
            Some(Target::Record(id)) => match &desc {
                Some(d) => format!("[[{id}|{d}]]"),
                None => format!("[[{id}]]"),
            },
            Some(Target::Attachment(vp)) => {
                let rel = relpath(here, vp);
                match &desc {
                    None if IMAGE_EXTS.contains(&ext(&path).as_str()) => format!("![](<{rel}>)"),
                    _ => {
                        let label = desc.clone().unwrap_or_else(|| {
                            path.file_name()
                                .map(|n| n.to_string_lossy().to_string())
                                .unwrap_or_default()
                        });
                        format!("[{label}](<{rel}>)")
                    }
                }
            }
            None => {
                warnings.push(format!("{}: unresolved link `{raw}`", origin.display()));
                return c[0].to_string();
            }
        };
        repl.push(out);
        format!("TTLINKPH{}X", repl.len() - 1)
    });
    let mut md = pandoc_org_to_gfm(&replaced)?;
    for (i, r) in repl.iter().enumerate().rev() {
        md = md.replace(&format!("TTLINKPH{i}X"), r);
    }
    Ok(md)
}

fn render(p: &Planned, body: &str) -> String {
    let mut s = String::from("---\n");
    let _ = writeln!(s, "title: {}", serde_json::to_string(&p.title).unwrap());
    for (k, v) in &p.fields {
        let _ = writeln!(s, "{k}: {}", serde_json::to_string(v).unwrap());
    }
    s.push_str("---\n\n");
    s.push_str(body.trim_start_matches('\n'));
    if !p.appendix.is_empty() {
        if !s.ends_with("\n\n") {
            s.push('\n');
        }
        s.push_str(&p.appendix);
    }
    s
}

pub fn import_org(src: &Path, out: &Path, game: &str) -> anyhow::Result<String> {
    let src = src
        .canonicalize()
        .with_context(|| format!("reading {}", src.display()))?;
    if out.exists() && std::fs::read_dir(out)?.next().is_some() {
        bail!(
            "{} exists and is not empty; import into a new folder",
            out.display()
        );
    }
    let mut plan = Plan::default();
    let act_re = Regex::new(r"(?i)^act[e]?\s*[-_]?\s*(\d+)$").unwrap();
    let scene_re = Regex::new(r"^(\d+)\s*[.)-]\s*(.+)$").unwrap();
    let mut scenes: Vec<(u32, u32, String)> = vec![]; // (act, order, id)
    let mut journal: Option<PathBuf> = None;

    for entry in sorted_entries(&src)? {
        let name = entry.file_name().unwrap().to_string_lossy().to_string();
        let lname = name.to_lowercase();
        if entry.is_file() {
            match (lname.as_str(), ext(&entry).as_str()) {
                ("campagne.org" | "campaign.org" | "campagne.md" | "campaign.md", _) => {
                    plan.ids.insert("campaign".into());
                    let title = plan.title_of(&entry, "Campagne");
                    plan.add(
                        Planned {
                            id: "campaign".into(),
                            kind: "campaign".into(),
                            vault_path: "campaign.md".into(),
                            title,
                            fields: vec![],
                            source: Plan::source_for(&entry),
                            appendix: String::new(),
                        },
                        Some(&entry),
                    );
                }
                ("journal.org", _) => journal = Some(entry.clone()),
                (_, "org" | "md") => {
                    plan.file_record(&entry, "note", "notes", &slugify(&stem(&entry)))
                }
                _ => plan.attach(&entry, format!("campaign/{name}")),
            }
            continue;
        }
        match lname.as_str() {
            "persos" | "pnj" | "pnjs" | "npcs" | "characters" => {
                for d in sorted_entries(&entry)? {
                    if d.is_dir() {
                        let n = d.file_name().unwrap().to_string_lossy().to_string();
                        plan.folder_record(
                            &d,
                            "character",
                            "characters",
                            &slugify(&n),
                            &n,
                            vec![],
                        )?;
                    } else if matches!(ext(&d).as_str(), "org" | "md") {
                        plan.file_record(&d, "character", "characters", &slugify(&stem(&d)));
                    }
                }
            }
            "pjs" | "pcs" => {
                for d in sorted_entries(&entry)? {
                    if d.is_dir() {
                        let n = d.file_name().unwrap().to_string_lossy().to_string();
                        plan.folder_record(&d, "pc", "pcs", &slugify(&n), &n, vec![])?;
                    } else if matches!(ext(&d).as_str(), "org" | "md") {
                        plan.file_record(
                            &d,
                            "note",
                            "notes",
                            &format!("{lname}-{}", slugify(&stem(&d))),
                        );
                    }
                }
            }
            "scenes" => {
                for act_dir in sorted_entries(&entry)? {
                    let act_name = act_dir.file_name().unwrap().to_string_lossy().to_string();
                    let Some(act) = act_re
                        .captures(&act_name)
                        .and_then(|c| c[1].parse::<u32>().ok())
                    else {
                        if act_dir.is_dir() {
                            plan.folder_record(
                                &act_dir,
                                "note",
                                "notes",
                                &slugify(&act_name),
                                &act_name,
                                vec![],
                            )?;
                        } else if matches!(ext(&act_dir).as_str(), "org" | "md") {
                            plan.file_record(&act_dir, "note", "notes", &slugify(&stem(&act_dir)));
                        }
                        continue;
                    };
                    for s in sorted_entries(&act_dir)? {
                        let sname = s.file_name().unwrap().to_string_lossy().to_string();
                        if s.is_dir() {
                            if let Some(c) = scene_re.captures(&sname) {
                                let order: u32 = c[1].parse()?;
                                let pretty = capitalize(c[2].trim());
                                let id = plan.folder_record(
                                    &s,
                                    "scene",
                                    "scenes",
                                    &slugify(&pretty),
                                    &pretty,
                                    vec![
                                        ("act".into(), json!(act)),
                                        ("order".into(), json!(order)),
                                    ],
                                )?;
                                // the scene title is the folder name, not "Data"
                                if let Some(r) = plan.records.iter_mut().find(|r| r.id == id) {
                                    r.title = pretty;
                                }
                                scenes.push((act, order, id));
                            } else {
                                let pretty = capitalize(&sname.replace('_', " "));
                                plan.folder_record(
                                    &s,
                                    "place",
                                    "places",
                                    &slugify(&sname),
                                    &pretty,
                                    vec![],
                                )?;
                            }
                        } else if matches!(ext(&s).as_str(), "org" | "md") {
                            plan.file_record(
                                &s,
                                "note",
                                "notes",
                                &format!("acte{act}-{}", slugify(&stem(&s))),
                            );
                        }
                    }
                }
            }
            "handouts" => {
                for f in sorted_entries(&entry)? {
                    if !f.is_file() {
                        continue;
                    }
                    let id = plan.unique(&slugify(&stem(&f)));
                    let fname = f.file_name().unwrap().to_string_lossy().to_string();
                    let vp = format!("handouts/{id}/{fname}");
                    let body = if IMAGE_EXTS.contains(&ext(&f).as_str()) {
                        format!("![](<{id}/{fname}>)\n")
                    } else {
                        format!("[{fname}](<{id}/{fname}>)\n")
                    };
                    plan.attach(&f, vp);
                    plan.records.push(Planned {
                        id,
                        kind: "handout".into(),
                        vault_path: format!("handouts/{}.md", slugify(&stem(&f))),
                        title: stem(&f),
                        fields: vec![],
                        source: Source::None,
                        appendix: body,
                    });
                }
            }
            _ => {
                plan.folder_record(&entry, "note", "notes", &slugify(&name), &name, vec![])?;
            }
        }
    }
    // handouts with a deduplicated id need a matching path
    for r in plan.records.iter_mut().filter(|r| r.kind == "handout") {
        r.vault_path = format!("handouts/{}.md", r.id);
    }

    if let Some(j) = &journal {
        let text = std::fs::read_to_string(j)?;
        let (rest, sessions) = split_journal(&text);
        let note_id = plan.unique("journal");
        let mut appendix = String::new();
        for (num, title, body) in sessions {
            let id = plan.unique(&format!("seance-{num}"));
            let _ = writeln!(appendix, "- [[{id}|{title}]]");
            plan.records.push(Planned {
                id: id.clone(),
                kind: "session".into(),
                vault_path: format!("sessions/{id}.md"),
                title,
                fields: vec![("number".into(), json!(num))],
                source: Source::OrgText {
                    text: body,
                    origin: j.clone(),
                },
                appendix: String::new(),
            });
        }
        if !appendix.is_empty() {
            appendix = format!("## Séances\n\n{appendix}");
        }
        let title = org_title(&text).unwrap_or_else(|| "Journal".into());
        plan.add(
            Planned {
                id: note_id,
                kind: "note".into(),
                vault_path: "notes/journal.md".into(),
                title,
                fields: vec![],
                source: Source::OrgText {
                    text: rest,
                    origin: j.clone(),
                },
                appendix,
            },
            Some(j),
        );
    }

    // initial scene DAG: order K leads to every scene of the next order
    let mut by_act: BTreeMap<u32, BTreeMap<u32, Vec<String>>> = BTreeMap::new();
    for (act, order, id) in &scenes {
        by_act
            .entry(*act)
            .or_default()
            .entry(*order)
            .or_default()
            .push(id.clone());
    }
    let mut next: HashMap<String, Vec<String>> = HashMap::new();
    for orders in by_act.values() {
        let keys: Vec<&u32> = orders.keys().collect();
        for w in keys.windows(2) {
            for from in &orders[w[0]] {
                next.insert(from.clone(), orders[w[1]].clone());
            }
        }
    }
    for r in plan.records.iter_mut() {
        if let Some(n) = next.remove(&r.id) {
            r.fields.push(("next".into(), json!(n)));
        }
    }

    // write everything
    let config = Config {
        game: game.into(),
        ..Config::default()
    };
    Vault::init(out, &config)?;
    let mut warnings = std::mem::take(&mut plan.warnings);
    for p in &plan.records {
        let body = match &p.source {
            Source::None => String::new(),
            Source::Md(path) => {
                let t = std::fs::read_to_string(path)?;
                match tametable_core::markdown::split_frontmatter(&t) {
                    Some((_, _, b)) => t[b..].to_string(),
                    None => t,
                }
            }
            Source::Org(path) => {
                let t = std::fs::read_to_string(path)?;
                convert_org(&t, path, &p.vault_path, &plan, &mut warnings)?
            }
            Source::OrgText { text, origin } => {
                convert_org(text, origin, &p.vault_path, &plan, &mut warnings)?
            }
        };
        let dest = out.join(&p.vault_path);
        std::fs::create_dir_all(dest.parent().unwrap())?;
        std::fs::write(&dest, render(p, &body))?;
    }
    for (from, vp) in &plan.attachments {
        let dest = out.join(vp);
        std::fs::create_dir_all(dest.parent().unwrap())?;
        std::fs::copy(from, &dest)?;
    }

    let mut report = String::new();
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for r in &plan.records {
        *counts.entry(r.kind.as_str()).or_default() += 1;
    }
    let _ = writeln!(report, "Imported {} into {}", src.display(), out.display());
    for (k, n) in counts {
        let _ = writeln!(report, "  {k:<10} {n}");
    }
    let _ = writeln!(report, "  attachments {}", plan.attachments.len());
    for w in &warnings {
        let _ = writeln!(report, "warning: {w}");
    }
    let v = Vault::open(out)?;
    let _ = writeln!(
        report,
        "{} records, {} issue(s) (run `tametable check`)",
        v.records.len(),
        v.issues.len()
    );
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relpaths() {
        assert_eq!(
            relpath("scenes", "scenes/police/plan.png"),
            "police/plan.png"
        );
        assert_eq!(
            relpath("scenes/police", "handouts/x/a.png"),
            "../../handouts/x/a.png"
        );
        assert_eq!(relpath("", "notes/a.md"), "notes/a.md");
    }

    #[test]
    fn journal_split() {
        let t = "#+title: Journal\n* Infos\nstuff\n* Log\n** Séance 1\n- a\n*** Détail\nb\n** Séance 2\nc\n* After\nd\n";
        let (rest, s) = split_journal(t);
        assert_eq!(s.len(), 2);
        assert_eq!(s[0].0, 1);
        assert_eq!(s[0].2, "- a\n* Détail\nb\n");
        assert_eq!(s[1].2, "c\n");
        assert!(rest.contains("* Infos\nstuff\n"));
        assert!(!rest.contains("* Log"));
        assert!(rest.contains("* After\nd\n"));
    }

    #[test]
    fn org_titles() {
        assert_eq!(org_title("#+title: Data\n"), None);
        assert_eq!(org_title("#+TITLE: Théano\n").as_deref(), Some("Théano"));
    }
}
