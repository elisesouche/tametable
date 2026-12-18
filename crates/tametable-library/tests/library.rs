//! The library end to end on text sources (no pdftotext needed): extract,
//! index, search, incremental rebuilds, sections as documents, OCR of a
//! folder of scans through a fake OCR program.

use tametable_library::Library;
use tametable_library::assess::Flag;
use tametable_library::index::Filters;
use tametable_library::units::{Method, Ocr};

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
        "# Effet RK\nLa Traque monte par paliers d’intensité.\n\n## Paliers\nUn, deux, trois.\n",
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
fn extract_index_search() {
    let (dir, file) = setup();
    let cache = dir.path().join("cache");
    let mut lib = Library::open_with_cache(&file, &cache).unwrap();
    assert!(!lib.indexed());
    let mut log = vec![];
    lib.build(false, &mut |l| log.push(l.to_string())).unwrap();
    assert_eq!(log.len(), 2, "{log:?}");

    // Units: pages, watermark stripped, page 2 a title page.
    let units = lib.units("quintessence").unwrap();
    assert_eq!(units.len(), 3);
    assert!(!units[0].text.contains("example.com"));
    assert!(units[0].flag.is_none());
    assert_eq!(units[1].flag, Some(Flag::Sparse));
    let st = &lib.stats()["quintessence"];
    assert_eq!((st.units, st.unreadable, st.sparse, st.ocr), (3, 0, 1, 0));

    // Search: stemmed, accent-folded, with citations and printed pages.
    let hits = lib
        .search("sapiences vehicule", &Filters::default(), 10)
        .unwrap();
    assert_eq!(hits[0].book, "quintessence");
    assert_eq!(hits[0].loc, "1");
    assert_eq!(hits[0].label, "p. 0");
    assert_eq!(hits[0].citation, "[[book:quintessence#1]]");
    assert!(!hits[0].highlights.is_empty());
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

    // A reader opened afterwards sees the index.
    let other = Library::open_with_cache(&file, &cache).unwrap();
    assert!(other.indexed());
    assert!(other.has_loc("quintessence", "3"));
    assert!(!other.has_loc("quintessence", "4"));
    assert!(other.has_loc("notes", "effet-rk"));
}

#[test]
fn sections_are_documents() {
    let (dir, file) = setup();
    let mut lib = Library::open_with_cache(&file, &dir.path().join("cache")).unwrap();
    lib.build(false, &mut |_| {}).unwrap();

    // A text source's headings are its TOC; the child is a heading of the
    // parent's document.
    assert_eq!(lib.toc("notes").len(), 2);
    let docs = lib.docs("notes").unwrap();
    assert_eq!(docs.len(), 1);
    let d = lib.doc("notes", None, Some("paliers")).unwrap();
    assert_eq!(d.section.slug, "effet-rk");
    assert_eq!(
        d.text,
        "La Traque monte par paliers d’intensité.\n\n## Paliers\n\nUn, deux, trois.\n"
    );
    assert!(d.pages.iter().any(|p| p.loc == "paliers" && p.line == 2));
    assert!(d.prev.is_none() && d.next.is_none());

    // A PDF-like book without a TOC is cut in plain chunks; the GM's
    // sections.json replaces that, and is read on every call.
    let docs = lib.docs("quintessence").unwrap();
    assert_eq!(docs.len(), 1);
    assert!(docs[0].title.starts_with("Pages"));
    let book = lib.data.join("quintessence");
    std::fs::create_dir_all(&book).unwrap();
    std::fs::write(
        book.join("sections.json"),
        r#"[{"title": "Le Chariot", "level": 1, "start": "1"},
            {"title": "Les ennemis", "level": 1, "start": "3"},
            {"title": "Ailleurs", "level": 1, "start": "99"}]"#,
    )
    .unwrap();
    let docs = lib.docs("quintessence").unwrap();
    let titles: Vec<_> = docs.iter().map(|s| s.title.as_str()).collect();
    assert_eq!(titles, ["Le Chariot", "Les ennemis"]);
    let d = lib.doc("quintessence", None, Some("3")).unwrap();
    assert_eq!(d.section.slug, "les-ennemis");
    assert_eq!(d.prev.unwrap().slug, "le-chariot");
    assert!(d.text.starts_with("Les Templiers traquent"));
    let d = lib.doc("quintessence", Some("le-chariot"), None).unwrap();
    // the empty page 2 points where the next one would start
    let marks: Vec<_> = d.pages.iter().map(|p| p.loc.as_str()).collect();
    assert_eq!(marks, ["1", "2"]);
    assert_eq!(d.next.unwrap().title, "Les ennemis");
    assert!(lib.doc("quintessence", Some("nope"), None).is_err());
    assert!(lib.doc("quintessence", None, Some("nope")).is_err());
}

#[test]
fn scans_go_through_ocr_and_the_index_follows() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir(root.join("scans")).unwrap();
    for n in ["a.png", "b.png"] {
        std::fs::write(root.join("scans").join(n), n).unwrap();
    }
    std::fs::write(
        root.join("library.toml"),
        "[[book]]\nid = \"scan\"\ntitle = \"Scan\"\npath = \"scans\"\n",
    )
    .unwrap();
    std::fs::write(
        root.join("ocr.sh"),
        "#!/bin/sh\necho 'Le Grand Œuvre exige que le Nephilim traverse les quatre éléments, du Feu à la Terre, \
        en gardant intacte la mémoire de ses vies passées et de ses Simulacres successifs.'\n",
    )
    .unwrap();
    let cache = root.join("cache");
    let mut lib = Library::open_with_cache(&root.join("library.toml"), &cache).unwrap();

    // Without OCR the scans stay unreadable, and the log says why.
    let mut log = vec![];
    lib.build(false, &mut |l| log.push(l.to_string())).unwrap();
    assert!(log.iter().any(|l| l.contains("tesseract")), "{log:?}");
    assert_eq!(lib.stats()["scan"].unreadable, 2);
    assert!(
        lib.search("grand oeuvre", &Filters::default(), 5)
            .unwrap()
            .is_empty()
    );

    // With it, the pages are read and indexed, with no change to the source.
    lib.ocr = Some(Ocr {
        argv: vec![
            "sh".into(),
            root.join("ocr.sh").display().to_string(),
            "{image}".into(),
        ],
    });
    let mut log = vec![];
    lib.build(false, &mut |l| log.push(l.to_string())).unwrap();
    assert!(log.iter().any(|l| l.contains("OCR read 2 of 2")), "{log:?}");
    let st = &lib.stats()["scan"];
    assert_eq!((st.unreadable, st.ocr), (0, 2));
    assert_eq!(lib.units("scan").unwrap()[0].method, Method::Ocr);
    let hits = lib.search("grand oeuvre", &Filters::default(), 5).unwrap();
    assert_eq!(hits.len(), 2);
    assert_eq!(hits[0].book, "scan");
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

#[test]
fn build_reports_its_progress() {
    use std::sync::Mutex;
    use tametable_library::{Progress, Watch};
    let (dir, file) = setup();
    let mut lib = Library::open_with_cache(&file, &dir.path().join("cache")).unwrap();
    let seen: Mutex<Vec<Progress>> = Mutex::new(vec![]);
    let sink = |p: &Progress| seen.lock().unwrap().push(p.clone());
    lib.build_with(false, &mut |_| {}, &Watch::new(&sink, None))
        .unwrap();
    let seen = seen.into_inner().unwrap();
    let phases: Vec<&str> = seen.iter().map(|p| p.phase).collect();
    // extracting, then indexing, then saving, never back
    let rank = |s: &str| {
        ["extracting", "indexing", "saving"]
            .iter()
            .position(|x| *x == s)
    };
    assert!(
        phases.windows(2).all(|w| rank(w[0]) <= rank(w[1])),
        "{phases:?}"
    );
    assert!(phases.contains(&"extracting") && phases.contains(&"indexing"));
    let last = seen.last().unwrap();
    assert_eq!((last.phase, last.books, last.done), ("saving", 2, 2));
    assert!(last.active.is_empty());
    assert!(
        last.line().starts_with("saving 2/2 books"),
        "{}",
        last.line()
    );
    // a book was seen being read before it was done
    assert!(
        seen.iter()
            .any(|p| p.active.iter().any(|a| a.step == "reading text"))
    );
}

#[test]
fn a_cancelled_build_stops_and_keeps_nothing_half_done() {
    use std::sync::atomic::AtomicBool;
    use tametable_library::Watch;
    let (dir, file) = setup();
    let mut lib = Library::open_with_cache(&file, &dir.path().join("cache")).unwrap();
    let stop = AtomicBool::new(true);
    let err = lib
        .build_with(false, &mut |_| {}, &Watch::new(&|_| {}, Some(&stop)))
        .unwrap_err();
    assert!(format!("{err:#}").contains("stopped"), "{err:#}");
    assert!(!lib.indexed());
    // a later build, not cancelled, does the whole job
    lib.build(false, &mut |_| {}).unwrap();
    assert!(lib.indexed());
    assert_eq!(lib.units("quintessence").unwrap().len(), 3);
}
