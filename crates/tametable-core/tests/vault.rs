use std::path::Path;
use tametable_core::{Issue, Vault, VaultError};

fn copy_dir(src: &Path, dst: &Path) {
    for e in walkdir::WalkDir::new(src) {
        let e = e.unwrap();
        let to = dst.join(e.path().strip_prefix(src).unwrap());
        if e.file_type().is_dir() {
            std::fs::create_dir_all(&to).unwrap();
        } else {
            std::fs::copy(e.path(), &to).unwrap();
        }
    }
}

fn fixture() -> (tempfile::TempDir, Vault) {
    let dir = tempfile::tempdir().unwrap();
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/vault");
    copy_dir(&src, dir.path());
    let v = Vault::open(dir.path()).unwrap();
    (dir, v)
}

#[test]
fn scans_layout() {
    let (_d, v) = fixture();
    assert_eq!(v.get("campaign").unwrap().kind, "campaign");
    assert_eq!(v.get("theano").unwrap().kind, "character");
    let police = v.get("police").unwrap();
    assert_eq!(police.children, ["police/audition"]);
    assert_eq!(police.attachments, ["scenes/police/plan.png"]);
    let sub = v.get("police/audition").unwrap();
    assert_eq!(sub.parent.as_deref(), Some("police"));
    assert_eq!(sub.title, "Audition d'Helder");
}

#[test]
fn resolves_titles_and_aliases() {
    let (_d, v) = fixture();
    assert_eq!(v.resolve("Théano Papadopoulou").unwrap().id, "theano");
    assert_eq!(v.resolve("théano").unwrap().id, "theano");
    assert_eq!(v.resolve("commissariat").unwrap().id, "commissariat-meudon");
    let back: Vec<_> = v.backlinks("theano").iter().map(|r| r.id.clone()).collect();
    assert_eq!(back, ["encheres"]);
}

#[test]
fn link_graph_merges_links_and_refs() {
    let (_d, v) = fixture();
    let edges = v.link_graph();
    let from_encheres: Vec<_> = edges
        .iter()
        .filter(|e| e.from == "encheres")
        .map(|e| e.to.as_str())
        .collect();
    // `theano` is both a ref and a body link (by title): one edge
    assert_eq!(from_encheres, ["club", "demeure", "police", "theano"]);
    assert!(edges.iter().all(|e| e.from != e.to));
    assert!(edges.windows(2).all(|w| w[0] < w[1]));
}

#[test]
fn scene_graph_and_issues() {
    let (_d, v) = fixture();
    let g = v.scene_graph();
    assert_eq!(g.nodes.len(), 4);
    let mut edges: Vec<_> = g
        .edges
        .iter()
        .map(|e| format!("{}>{}", e.from, e.to))
        .collect();
    edges.sort();
    assert_eq!(
        edges,
        ["encheres>club", "encheres>police", "intro>encheres"]
    );
    assert_eq!(
        g.edges
            .iter()
            .find(|e| e.to == "club")
            .unwrap()
            .condition
            .as_deref(),
        Some("si les PJ suivent les néonazis")
    );
    assert!(v.issues.contains(&Issue::BrokenLink {
        from: "police".into(),
        target: "missing-one".into()
    }));
    assert!(v.issues.contains(&Issue::OutsideLayout {
        path: "stray.txt".into()
    }));
    assert!(
        v.issues
            .iter()
            .any(|i| matches!(i, Issue::FrontmatterError { id, .. } if id == "broken-fm"))
    );
    assert!(
        !v.issues
            .iter()
            .any(|i| matches!(i, Issue::Cycle { .. } | Issue::IsolatedScene { .. }))
    );
}

#[test]
fn create_write_conflict() {
    let (_d, mut v) = fixture();
    let id = v
        .create("character", "Delphine Aubry", Some("Lieutenante.\n"))
        .unwrap();
    assert_eq!(id, "delphine-aubry");
    assert!(v.root.join("characters/delphine-aubry.md").exists());
    assert_eq!(v.get(&id).unwrap().title, "Delphine Aubry");
    assert_eq!(
        v.create("character", "Delphine Aubry", None).unwrap(),
        "delphine-aubry-2"
    );

    let h = v.get(&id).unwrap().hash.clone();
    v.write(&id, "---\ntitle: Delphine\n---\n", Some(&h))
        .unwrap();
    match v.write(&id, "x", Some(&h)) {
        Err(VaultError::Conflict { current, .. }) => assert!(current.contains("Delphine")),
        other => panic!("expected conflict, got {other:?}"),
    }
    let child = v.create_child("police", "PV d'audition", None).unwrap();
    assert_eq!(child, "police/pv-d-audition");
}

#[test]
fn set_field_keeps_rest() {
    let (_d, mut v) = fixture();
    v.set_field("demeure", "geo", Some(&serde_json::json!([1.5, 2.5])))
        .unwrap();
    let t = v.read("demeure").unwrap();
    assert_eq!(
        t,
        "---\ntitle: La demeure De La Peyre\ngeo: [1.5,2.5]\n---\n"
    );
}

#[test]
fn rename_rewrites_everything() {
    let (_d, mut v) = fixture();
    let (new_id, n) = v.rename("police", "Commissariat scène").unwrap();
    assert_eq!(new_id, "commissariat-scene");
    // encheres next, audition body, helder body, police self-link to sub
    assert!(n >= 4, "{n}");
    assert!(v.root.join("scenes/commissariat-scene.md").exists());
    assert!(
        v.root
            .join("scenes/commissariat-scene/audition.md")
            .exists()
    );
    assert!(v.root.join("scenes/commissariat-scene/plan.png").exists());
    assert!(
        v.read("encheres")
            .unwrap()
            .contains("- commissariat-scene\n")
    );
    assert!(
        v.read("helder")
            .unwrap()
            .contains("[[commissariat-scene/audition]]")
    );
    assert!(
        v.read("commissariat-scene/audition")
            .unwrap()
            .contains("[[commissariat-scene]]")
    );
    assert!(
        !v.issues
            .iter()
            .any(|i| matches!(i, Issue::BrokenLink { target, .. } if target.contains("police")))
    );
}

#[test]
fn move_and_delete() {
    let (_d, mut v) = fixture();
    v.move_kind("police", "note").unwrap();
    assert_eq!(v.get("police").unwrap().kind, "note");
    assert!(v.root.join("notes/police/plan.png").exists());
    v.delete("police").unwrap();
    assert!(v.get("police").is_err());
    assert!(v.get("police/audition").is_err());
    assert!(v.root.join(".tametable/trash").is_dir());
}

#[test]
fn attach_files() {
    let (_d, mut v) = fixture();
    let p = v
        .attach("police/audition", "../evil/plan.png", b"x")
        .unwrap();
    assert_eq!(p, "scenes/police/plan-2.png");
    assert!(v.get("police").unwrap().attachments.contains(&p));
}

#[test]
fn backlinks_follow_edits() {
    let (_d, mut v) = fixture();
    assert!(v.backlinks("club").iter().any(|r| r.id == "encheres"));
    // a new record linking by title shows up; the index is rebuilt on reload
    v.create("note", "Rappel", Some("Voir [[Théano Papadopoulou]].\n"))
        .unwrap();
    let back: Vec<_> = v.backlinks("theano").iter().map(|r| r.id.clone()).collect();
    assert_eq!(back, ["encheres", "rappel"]);
    assert!(v.backlinks("nobody").is_empty());
}

#[test]
fn broken_config_keeps_the_last_good_one() {
    let (d, mut v) = fixture();
    let kinds = v.config.kinds.clone();
    std::fs::write(d.path().join(".tametable/config.toml"), "kind = [").unwrap();
    v.reload().unwrap();
    assert_eq!(v.config.kinds, kinds);
    assert!(
        v.issues
            .iter()
            .any(|i| matches!(i, Issue::ConfigError { .. }))
    );
}

#[test]
fn unlinked_mentions_and_linking_them() {
    let (d, mut v) = fixture();
    let note = d.path().join("notes/rumeur.md");
    std::fs::write(
        &note,
        "---\ntitle: Rumeur\n---\nOn a vu Theano au club.\nThéano Papadopoulou aussi.\n",
    )
    .unwrap();
    v.reload().unwrap();
    let m = v.unlinked_mentions("theano").unwrap();
    // `encheres` already links to theano: only the new note shows
    let found: Vec<_> = m
        .iter()
        .map(|m| (m.from.as_str(), m.text.as_str(), m.line))
        .collect();
    assert_eq!(
        found,
        [
            ("rumeur", "Theano", 4),
            ("rumeur", "Théano Papadopoulou", 5)
        ]
    );
    assert_eq!(
        (m[0].before.as_str(), m[0].after.as_str()),
        ("On a vu ", " au club.")
    );

    // stale offsets are refused
    assert!(matches!(
        v.link_mention("rumeur", "theano", m[0].start + 1, m[0].end),
        Err(VaultError::Conflict { .. })
    ));
    v.link_mention("rumeur", "theano", m[1].start, m[1].end)
        .unwrap();
    v.link_mention("rumeur", "theano", m[0].start, m[0].end)
        .unwrap();
    let text = std::fs::read_to_string(&note).unwrap();
    assert!(text.contains("On a vu [[theano|Theano]] au club.\n[[theano]] aussi."));
    assert!(v.unlinked_mentions("theano").unwrap().is_empty());
    assert!(v.backlinks("theano").iter().any(|r| r.id == "rumeur"));
}

#[test]
fn book_citations_are_not_record_links() {
    let (_d, v) = fixture();
    let theano = &v.records["theano"];
    assert_eq!(
        theano.book_links().collect::<Vec<_>>(),
        [("quintessence", Some("42"))]
    );
    assert_eq!(theano.targets().count(), 0);
    assert!(
        !v.issues
            .iter()
            .any(|i| matches!(i, Issue::BrokenLink { target, .. } if target.starts_with("book:")))
    );
    assert!(!v.link_graph().iter().any(|e| e.from == "theano"));
}

#[test]
fn search_ranks_titles_and_finds_bodies() {
    let (_d, v) = fixture();
    let first = v.records.values().next().unwrap();
    let word = first
        .title
        .split_whitespace()
        .next()
        .unwrap()
        .to_uppercase();
    let hits = v.search(&word, 10);
    assert!(hits.iter().any(|h| h.id == first.id));
    assert!(v.search("", 10).is_empty());
    assert!(v.search("zzzqqqxxx", 10).is_empty());
    for h in &hits {
        let units: Vec<u16> = h.snippet.encode_utf16().collect();
        for (a, b) in &h.highlights {
            assert!(*b <= units.len() && a < b);
        }
    }
}

#[test]
fn new_records_follow_their_kind_template() {
    let (_d, mut v) = fixture();
    let dir = v.root.join(".tametable/templates");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("character.md"),
        "---\ntitle: x\nfactions: []\n---\n\n# {{title}}\n\nVu le {{date}}.\n",
    )
    .unwrap();
    // the template's keys are kept, its title replaced (and quoted)
    let id = v.create("character", "Léa: \"la Rousse\"", None).unwrap();
    let text = v.read(&id).unwrap();
    assert!(
        text.starts_with("---\ntitle: \"Léa: \\\"la Rousse\\\"\"\nfactions: []\n---\n"),
        "{text}"
    );
    assert!(text.contains("# Léa: \"la Rousse\"\n"), "{text}");
    assert!(!text.contains("{{date}}"), "{text}");
    assert_eq!(v.get(&id).unwrap().title, "Léa: \"la Rousse\"");
    // a body given by the caller wins over the template
    let id = v.create("character", "Paul", Some("Rien.\n")).unwrap();
    assert_eq!(v.read(&id).unwrap(), "---\ntitle: \"Paul\"\n---\n\nRien.\n");
    // no template for this kind
    let id = v.create("item", "Clé", None).unwrap();
    assert_eq!(v.read(&id).unwrap(), "---\ntitle: \"Clé\"\n---\n\n");
}

#[test]
fn templates_without_frontmatter_get_one() {
    let t = tametable_core::vault::fill_template("## {{title}} ({{date}})\n", "Bal", "2026-12-18");
    assert_eq!(t, "---\ntitle: \"Bal\"\n---\n\n## Bal (2026-12-18)\n");
}

#[test]
fn deletes_never_overwrite_the_trash() {
    let (_d, mut v) = fixture();
    v.create("note", "Brouillon", Some("premier\n")).unwrap();
    v.delete("brouillon").unwrap();
    v.create("note", "Brouillon", Some("second\n")).unwrap();
    v.delete("brouillon").unwrap();
    let kept: Vec<String> = walkdir::WalkDir::new(v.root.join(".tametable/trash"))
        .into_iter()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_file())
        .map(|e| std::fs::read_to_string(e.path()).unwrap())
        .collect();
    assert_eq!(kept.len(), 2, "{kept:?}");
}

#[test]
fn moving_onto_an_existing_file_is_refused() {
    let (_d, mut v) = fixture();
    // a stray file with the same id in the target kind
    std::fs::write(v.root.join("notes/police.md"), "doublon\n").unwrap();
    v.reload().unwrap();
    assert!(matches!(
        v.move_kind("police", "note"),
        Err(VaultError::Exists(_))
    ));
    assert_eq!(
        std::fs::read_to_string(v.root.join("notes/police.md")).unwrap(),
        "doublon\n"
    );
}
