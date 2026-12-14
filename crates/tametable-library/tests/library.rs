//! The library end to end on text sources (no pdftotext needed): extract,
//! index, search, repairs replacing extracted text, incremental rebuilds.

use tametable_library::Library;
use tametable_library::assess::Flag;
use tametable_library::data::{BookData, Entity, Section, section_file};
use tametable_library::index::Filters;
use tametable_library::units::Method;

const PAGE1: &str = "- someone@example.com - 20240806/866/1/2\n\
Le Chariot est l’Arcane VII. Sa sapience consiste à maîtriser le Petit \
Véhicule, son Simulacre, et le Grand Véhicule, l’ensemble des connaissances \
humaines. Les Nephilim du Chariot étudient les arts et techniques humains \
pour espérer rejoindre enfin l’Agartha.";
const PAGE2: &str = "Intensité 2";
const PAGE3: &str = "Les Templiers traquent les Nephilim depuis le Moyen Âge. \
Leurs commanderies cachent des reliques et des orichalques dérobés aux \
Immortels; leurs chevaliers sont formés à reconnaître les signes du Ka \
et à mener l’enquête dans les sociétés secrètes de toutes les époques.";

fn setup() -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::write(
        root.join("quintessence.txt"),
        format!("{PAGE1}\u{c}{PAGE2}\u{c}{PAGE3}\u{c}"),
    )
    .unwrap();
    std::fs::write(
        root.join("notes.md"),
        "# Effet RK\nLa Traque monte par paliers d’intensité.\n",
    )
    .unwrap();
    std::fs::write(
        root.join("library.toml"),
        r#"
name = "Test"
strip = ['^- \S+@\S+ - \d{8}/']
[[book]]
id = "quintessence"
title = "Quintessence"
path = "quintessence.txt"
page_offset = 1
[[book]]
id = "notes"
title = "Notes"
kind = "lore"
path = "notes.md"
"#,
    )
    .unwrap();
    let file = root.join("library.toml");
    (dir, file)
}

#[test]
fn extract_index_search_repair() {
    let (dir, file) = setup();
    let cache = dir.path().join("cache");
    let mut lib = Library::open_with_cache(&file, &cache).unwrap();
    assert!(!lib.indexed());
    let mut log = vec![];
    lib.build(false, &mut |l| log.push(l.to_string())).unwrap();
    assert_eq!(log.len(), 2, "{log:?}");

    // Units: pages, watermark stripped, page 2 flagged.
    let units = lib.units("quintessence").unwrap();
    assert_eq!(units.len(), 3);
    assert!(!units[0].text.contains("example.com"));
    assert!(units[0].flag.is_none());
    // A near-empty page in a book of text: art or a title, not a scan.
    assert_eq!(units[1].flag, Some(Flag::Sparse));
    let st = &lib.stats()["quintessence"];
    assert_eq!(
        (st.units, st.flagged, st.sparse, st.unrepaired),
        (3, 0, 1, 0)
    );

    // Search: stemmed, accent-folded, with citations and printed pages.
    let hits = lib
        .search("sapiences vehicule", &Filters::default(), 10)
        .unwrap();
    assert_eq!(hits[0].book, "quintessence");
    assert_eq!(hits[0].loc, "1");
    assert_eq!(hits[0].label, "p. 0");
    assert_eq!(hits[0].citation, "[[book:quintessence#1]]");
    assert!(!hits[0].highlights.is_empty());
    // Filters.
    let f = Filters {
        kind: Some("lore"),
        ..Default::default()
    };
    let hits = lib.search("intensité", &f, 10).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].book, "notes");
    assert_eq!(hits[0].loc, "effet-rk");

    // Nothing changed: nothing re-indexed.
    let mut log = vec![];
    lib.build(false, &mut |l| log.push(l.to_string())).unwrap();
    assert!(log.is_empty(), "{log:?}");

    // A repair replaces the extracted text, and only that book is redone.
    let data = BookData::new(&lib.data, "quintessence");
    data.write_generated(
        "repaired/p0002.md",
        "Intensité 2: les Arcanes mineurs ont repéré les Nephilim; ils sacrifient une Quête.",
    )
    .unwrap();
    let mut log = vec![];
    lib.build(false, &mut |l| log.push(l.to_string())).unwrap();
    assert_eq!(log.len(), 1, "{log:?}");
    let u = &lib.read("quintessence", "2", 1).unwrap()[0];
    assert_eq!(u.method, Method::Llm);
    assert!(u.flag.is_some());
    assert_eq!(lib.stats()["quintessence"].unrepaired, 0);
    let hits = lib
        .search("arcanes mineurs", &Filters::default(), 10)
        .unwrap();
    assert_eq!(hits[0].loc, "2");

    // Sections and entities are searchable, by doctype too.
    data.write_generated(
        "sections/01-templiers.md",
        &section_file(&Section {
            title: "Les ennemis".into(),
            level: 1,
            start: "3".into(),
            end: "3".into(),
            entities: vec!["Templiers".into()],
            summary: "Les commanderies templières et leur chasse.".into(),
            file: String::new(),
        }),
    )
    .unwrap();
    let ents = vec![Entity {
        name: "Ordre du Temple".into(),
        kind: "faction".into(),
        aliases: vec!["Templiers".into()],
        note: "Chasseurs de Nephilim.".into(),
        locs: vec!["3".into()],
    }];
    data.write_generated("entities.json", &serde_json::to_string(&ents).unwrap())
        .unwrap();
    lib.build(false, &mut |_| {}).unwrap();
    let f = Filters {
        doctype: Some("section"),
        ..Default::default()
    };
    let hits = lib.search("commanderie", &f, 10).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].title, "Les ennemis");
    assert_eq!(lib.toc("quintessence")[0].start, "3");
    let e = lib.entity("templiers");
    assert_eq!(e.len(), 1);
    assert_eq!(e[0].entity.name, "Ordre du Temple");
    assert_eq!(lib.entity("temple")[0].book, "quintessence");

    // A reader opened afterwards sees the index.
    let other = Library::open_with_cache(&file, &cache).unwrap();
    assert!(other.indexed());
    assert!(other.has_loc("quintessence", "3"));
    assert!(!other.has_loc("quintessence", "4"));
    assert!(other.has_loc("notes", "effet-rk"));
}

#[test]
fn book_errors_do_not_stop_the_build() {
    let (dir, file) = setup();
    let mut t = std::fs::read_to_string(&file).unwrap();
    t.push_str("[[book]]\nid = \"gone\"\ntitle = \"Gone\"\npath = \"missing.txt\"\n");
    std::fs::write(&file, t).unwrap();
    let mut lib = Library::open_with_cache(&file, &dir.path().join("cache")).unwrap();
    let mut log = vec![];
    lib.build(false, &mut |l| log.push(l.to_string())).unwrap();
    assert!(log.iter().any(|l| l.starts_with("gone:")), "{log:?}");
    assert!(lib.stats()["gone"].error.is_some());
    assert_eq!(lib.units("quintessence").unwrap().len(), 3);
}
