//! `library enrich` end to end with a fake `claude`: a script that answers
//! each call by its JSON schema and logs it. The source is a "scan": a
//! folder of images, so every stage needs the LLM.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use tametable_core::settings::Llm;
use tametable_library::Library;
use tametable_library::enrich::Options;
use tametable_library::index::Filters;

const FAKE: &str = r##"#!/bin/sh
# Answers by the JSON schema of the call; logs one line per call.
cat > /dev/null
echo "$*" | grep -q -- '--tools Read' && tools=read || tools=none
case "$*" in
  *summary*) kind=section; out='{"summary":"La cité perdue, et comment la trouver.","entities":[{"name":"Agartha","type":"lieu","aliases":["la Cité"],"note":"La cité des Nephilim.","locs":["2","99"]}]}' ;;
  *entries*) kind=toc; out='{"entries":[{"title":"Chapitre un","level":1,"start":"1"},{"title":"Fantôme","level":1,"start":"77"}]}' ;;
  *) kind=repair; ls page.png > /dev/null || exit 3; out='{"text":"# Chapitre un\n\nLe chemin de l’Agartha passe par les orichalques."}' ;;
esac
echo "$kind $tools" >> "$FAKE_LOG"
printf '{"type":"result","is_error":false,"total_cost_usd":0.01,"structured_output":%s}\n' "$out"
"##;

fn calls(log: &Path) -> Vec<String> {
    std::fs::read_to_string(log)
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect()
}

#[test]
fn enrich_a_scan() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir(root.join("scans")).unwrap();
    for n in 1..=2 {
        std::fs::write(root.join(format!("scans/{n:02}.png")), b"not really a png").unwrap();
    }
    std::fs::write(
        root.join("library.toml"),
        "name = \"Test\"\n[[book]]\nid = \"rk\"\ntitle = \"Effet RK\"\npath = \"scans\"\nformat = \"images\"\n",
    )
    .unwrap();
    let fake = root.join("fake-claude");
    std::fs::write(&fake, FAKE).unwrap();
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    let log = root.join("calls.log");
    // SAFETY: this test binary runs this one test; the script reads it.
    unsafe { std::env::set_var("FAKE_LOG", &log) };
    let llm = Llm {
        command: fake.display().to_string(),
        jobs: 2,
        ..Llm::default()
    };
    let cache = root.join("cache");
    let manifest = root.join("library.toml");
    let mut lib = Library::open_with_cache(&manifest, &cache).unwrap();
    lib.build(false, &mut |_| {}).unwrap();
    let mut quiet = |_: &str| {};

    // The dry run counts and touches nothing: 2 repairs; the toc and the
    // sections can only be planned once the pages have text.
    let dry = Options {
        dry_run: true,
        ..Options::default()
    };
    let r = lib.enrich(&llm, &dry, &mut quiet).unwrap();
    assert_eq!(r.calls, 2);
    assert!(calls(&log).is_empty());
    assert!(!root.join("library/rk").exists());

    // One stage at a time, as the text of each feeds the next.
    let r = lib
        .enrich(
            &llm,
            &Options {
                repair: true,
                ..Options::default()
            },
            &mut quiet,
        )
        .unwrap();
    assert_eq!((r.done, r.failed), (2, 0), "{r:?}");
    assert!((r.cost_usd - 0.02).abs() < 1e-9);
    assert!(calls(&log).iter().all(|c| c == "repair read"));
    let r = lib
        .enrich(
            &llm,
            &Options {
                toc: true,
                ..Options::default()
            },
            &mut quiet,
        )
        .unwrap();
    assert_eq!(r.done, 1);
    // the entry starting on a page the book lacks is dropped
    let toc = lib.toc("rk");
    assert_eq!(toc.len(), 1);
    assert_eq!(toc[0].title, "Chapitre un");
    let r = lib
        .enrich(
            &llm,
            &Options {
                sections: true,
                ..Options::default()
            },
            &mut quiet,
        )
        .unwrap();
    assert_eq!((r.done, r.written), (1, 1), "{r:?}");
    assert_eq!(calls(&log)[3..], ["section none"]);

    let s = lib.sections("rk");
    assert_eq!(s.len(), 1);
    assert_eq!((s[0].start.as_str(), s[0].end.as_str()), ("1", "2"));
    assert_eq!(s[0].entities, ["Agartha"]);
    // entity pages outside the section are dropped; aliases find it
    let e = lib.entity("la cite");
    assert_eq!(e.len(), 1);
    assert_eq!(e[0].entity.locs, ["2"]);

    // Everything is in the index after a build.
    lib.build(false, &mut |_| {}).unwrap();
    let hits = lib.search("orichalques", &Filters::default(), 5).unwrap();
    assert!(
        hits.iter().any(|h| h.book == "rk" && h.loc == "1"),
        "{hits:?}"
    );

    // Resumable: nothing left to do.
    let n = calls(&log).len();
    let r = lib.enrich(&llm, &Options::default(), &mut quiet).unwrap();
    assert_eq!(r.calls, 0);
    assert_eq!(calls(&log).len(), n);

    // Forced, a hand-edited file is kept.
    let file = root.join("library/rk").join(&s[0].file);
    let edited = std::fs::read_to_string(&file).unwrap() + "\nMa note.\n";
    std::fs::write(&file, &edited).unwrap();
    let r = lib
        .enrich(
            &llm,
            &Options {
                sections: true,
                force: true,
                ..Options::default()
            },
            &mut quiet,
        )
        .unwrap();
    assert_eq!(r.kept, 1, "{r:?}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), edited);

    // A budget stops starting calls once reached (one worker: one call).
    let n = calls(&log).len();
    let one = Llm {
        jobs: 1,
        ..llm.clone()
    };
    let r = lib
        .enrich(
            &one,
            &Options {
                repair: true,
                force: true,
                budget_usd: Some(0.005),
                ..Options::default()
            },
            &mut quiet,
        )
        .unwrap();
    assert!(r.stopped_by_budget);
    assert_eq!(calls(&log).len(), n + 1);
}
