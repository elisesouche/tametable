//! The MCP tool logic on a copy of the core fixture vault, with a one-book
//! text library (no pdftotext needed).

use serde_json::Value;
use std::path::Path;
use tametable_library::Library;
use tametable_mcp::Tools;

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let dest = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_dir(&e.path(), &dest);
        } else {
            std::fs::copy(e.path(), dest).unwrap();
        }
    }
}

const PAGE: &str = "Les Nephilim sont des êtres de pur Ka, des esprits élémentaires qui \
s’incarnent dans des simulacres humains. Leur quête de l’Agartha les pousse à affronter le \
Pouvoir Épée et les sociétés secrètes. La sapience du Chariot guide leurs pas.";

fn setup() -> (tempfile::TempDir, Tools) {
    let dir = tempfile::tempdir().unwrap();
    let vault = dir.path().join("vault");
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../tametable-core/tests/fixtures/vault");
    copy_dir(&fixture, &vault);
    let config = vault.join(".tametable/config.toml");
    let old = std::fs::read_to_string(&config).unwrap();
    std::fs::write(&config, format!("library = \"../library.toml\"\n{old}")).unwrap();
    let pages: Vec<String> = (1..=42).map(|n| format!("{PAGE} Page {n}.")).collect();
    std::fs::write(dir.path().join("quintessence.txt"), pages.join("\u{c}")).unwrap();
    std::fs::write(
        dir.path().join("library.toml"),
        "name = \"Test\"\n[[book]]\nid = \"quintessence\"\ntitle = \"Quintessence\"\npath = \"quintessence.txt\"\nformat = \"text\"\n",
    )
    .unwrap();
    let cache = dir.path().join("cache");
    Library::open_with_cache(&dir.path().join("library.toml"), &cache)
        .unwrap()
        .build(false, &mut |_| {})
        .unwrap();
    let tools = Tools::with_cache(&vault, &cache).unwrap();
    (dir, tools)
}

fn ids(v: &Value) -> Vec<&str> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|r| r["id"].as_str().unwrap())
        .collect()
}

#[test]
fn vault_tools() {
    let (dir, t) = setup();
    let o = t.vault_overview().unwrap();
    assert_eq!(o["game"], "nephilim");
    assert!(ids(&o["records"]).contains(&"theano"));
    assert_eq!(o["library"]["books"], 1);

    assert_eq!(ids(&t.find_records("theano", None).unwrap()), ["theano"]);
    assert!(ids(&t.find_records("theano", Some("scene")).unwrap()).is_empty());

    // a partial title resolves when it is unique
    let r = t.get_record("Papadopoulou").unwrap();
    assert_eq!(r["id"], "theano");
    // or ranks first: a prefix beats a word inside another title
    std::fs::write(
        dir.path().join("vault/notes/vue.md"),
        "---\ntitle: Vue de Théano Papadopoulou\n---\n",
    )
    .unwrap();
    let r = t.get_record("Théano Pap").unwrap();
    assert_eq!(r["id"], "theano");
    assert!(r["body"].as_str().unwrap().starts_with("Consultante"));
    assert_eq!(r["book_citations"][0]["book"], "quintessence");
    // a citation is not a record link
    assert!(r["links"].as_array().unwrap().is_empty());

    let intro = t.get_record("intro").unwrap();
    assert_eq!(intro["refs"][0]["key"], "next");
    assert_eq!(intro["refs"][0]["id"], "encheres");
    let enc = t.get_record("encheres").unwrap();
    assert!(ids(&enc["backlinks"]).contains(&"intro"));

    let g = t.scene_graph().unwrap();
    assert!(
        g["edges"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["from"] == "intro" && e["to"] == "encheres")
    );

    assert!(t.get_record("nobody").is_err());

    // live: an edit on disk shows up on the next call
    std::fs::write(
        dir.path().join("vault/notes/new.md"),
        "---\ntitle: Nouvelle note\n---\n",
    )
    .unwrap();
    assert_eq!(ids(&t.find_records("nouvelle", None).unwrap()), ["new"]);
    assert!(t.get_record("vue").is_ok() && t.get_record("Papadopoulou").is_err());
}

#[test]
fn book_tools() {
    let (_dir, t) = setup();
    let books = t.list_books().unwrap();
    assert_eq!(books[0]["id"], "quintessence");
    assert_eq!(books[0]["pages"], 42);

    let q: tametable_mcp::SearchBooks =
        serde_json::from_value(serde_json::json!({ "query": "sapience chariot", "limit": 3 }))
            .unwrap();
    let hits = t.search_books(&q).unwrap();
    let first = &hits[0];
    assert_eq!(first["book"], "quintessence");
    assert!(
        first["citation"]
            .as_str()
            .unwrap()
            .starts_with("[[book:quintessence#")
    );

    let pages = t.read_book("quintessence", "41", 9).unwrap();
    // count is capped at 5, and the book ends at 42
    assert_eq!(pages.as_array().unwrap().len(), 2);
    assert_eq!(pages[1]["citation"], "[[book:quintessence#42]]");
    assert!(pages[1]["text"].as_str().unwrap().contains("Page 42"));

    assert!(t.read_book("nope", "1", 1).is_err());

    // no TOC in this book: plain chunks of pages, each with a citation
    let toc = t.book_toc("quintessence").unwrap();
    assert_eq!(toc["toc"], serde_json::json!([]));
    assert_eq!(toc["sections"].as_array().unwrap().len(), 3);
    assert_eq!(toc["sections"][0]["first"], "1");
    assert_eq!(toc["sections"][0]["citation"], "[[book:quintessence#1]]");
}
