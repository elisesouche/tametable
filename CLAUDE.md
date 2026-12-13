# Tametable: notes for agents

A GM tool, an "Obsidian for tabletop RPG campaigns". A local Rust server
indexes a **vault** of Markdown files. A browser UI provides a vim editor, a
scene DAG, a map and fuzzy finders. The README holds the user's original
requirements and the usage docs. The approved plan is in
`~/.claude/plans/plan-this-project-zesty-flask-of-c6d05869-9e5f-46f4-866f-3444f8d72224.md`.

**Status (2026-12-13):** milestone 1 is done and verified (core, server, UI,
Org importer). Nothing is committed yet: the files are staged, and the user
commits when they want to.

## Product decisions (made with the user; don't reopen them)

- **The files are the truth.** Records are plain Markdown + YAML frontmatter
  that stay usable without the app (and in Obsidian). The app never needs a
  database.
- **The layout is imposed.** `campaign.md` sits at the root, with one folder
  per kind (`scenes/ places/ characters/ pcs/ factions/ items/ sessions/
  notes/ handouts/`). The folder determines the kind. Kinds, their folders,
  their *ref keys* and their field schemas live in `.tametable/config.toml`,
  which keeps the core game-agnostic. Nephilim is the first game.
- **The UI comes first.** You explore the campaign mainly in the browser.
  The Emacs package is a later bonus. The user runs Doom Emacs with evil, so
  bindings are Doom-like: the `SPC` leader, which-key, vim everywhere.
- **Stack:** Rust (axum) + TypeScript (Svelte 5, Vite).
- **Links are transparent.** Write `[[id]]` or `[[id|text]]`. The editor
  shows the target's title and reveals the raw link only when the cursor is
  on it.
- **Campaign content is French. The UI strings are English.**

## Roadmap (from the plan)

- **M2, rules browser.** Index the extracted rulebook text with tantivy,
  serve the PDFs with pdf.js at the right page, add synthesized `rule`
  records citing `book#page`, and show results in the finder (`SPC s r`).
  - The text lives in `~/documents/ttrpg/Nephilim/textes/**/*.txt`.
  - The PDFs live in `bouquins (arthur)/` and `bouquins (louwen)/`.
  - `plerome/canon.md` maps PDF file names to their real titles.
- **M3, LLM.** A `tametable mcp` subcommand (the `rmcp` crate) exposing
  search, get_record, backlinks, scene_graph, rules_search and create_draft.
  Plus generating filler NPCs into drafts, never into canon. The user writes
  the real content themselves.
- **Emacs bonus.** `emacs/tametable.el`: a consult finder, `gd` on links,
  and a follow mode over the WebSocket `focus` messages.
- **M4.** Custom image maps for fictional worlds, 3D place views, a
  session-prep view, and possibly a Tauri wrapper.

## Repository map

```
flake.nix / .envrc        Nix dev shell: cargo, rustc, node 22, pnpm, pandoc
crates/tametable-core     vault model; no async, no HTTP
  src/config.rs           Config, KindDef (kinds, dirs, ref keys), defaults
  src/markdown.rs         text-level: frontmatter split, wikilinks, headings,
                          slugify, set_frontmatter_key, rewrite_refs, content_hash
  src/vault.rs            Vault: scan, Record, Issue, resolve, backlinks,
                          scene_graph, create/write/set_field/rename/move/delete/attach
  tests/vault.rs + tests/fixtures/vault/   integration tests on a fixture vault
crates/tametable-server   axum router, WebSocket, file watcher (lib, no main)
crates/tametable-cli      the `tametable` binary: init | serve | check | rename | import-org
  src/import.rs           one-shot Org → vault importer (uses pandoc)
web/                      Svelte 5 + TS + Vite 8
  src/lib/store.svelte.ts global state (runes): records, graph, places,
                          current record, history, panels, palette, WebSocket
  src/lib/commands.ts     command registry + SPC leader + which-key + global keys
  src/lib/links.ts        pure link and path helpers (unit-tested in links.test.ts)
  src/lib/cm/             CodeMirror: wikilinks.ts, decor.ts (images, frontmatter),
                          vimsetup.ts (global Vim actions), theme.ts
  src/components/         App, Editor, RecordHeader, Info, Tree, Graph, Map,
                          Palette, WhichKey
  e2e/smoke.mjs           Playwright browser smoke test (see Testing)
```

## Environment and commands

NixOS: cargo and node are **not** on PATH. Prefix commands with
`nix develop -c …` from the repo root. Use `nix develop .. -c` from `web/`.

- **Run tests:**
  - `nix develop -c cargo test --workspace`
  - `nix develop -c cargo clippy --workspace --all-targets` (kept warning-free)
  - `nix develop -c cargo fmt --all`
  - In `web/`: `nix develop .. -c pnpm test`, `pnpm check` (svelte-check, kept at 0 errors and 0 warnings) and `pnpm build`
- **Serve:** `cargo run -p tametable-cli -- serve <vault> [--port 7700]`.
  - It binds **127.0.0.1 only**.
  - It serves `web/dist`, located through a compile-time path to the repo.
  - For UI work, run `pnpm --dir web dev`; Vite proxies `/api`, `/files` and `/ws` to :7700.
- **Import:** `cargo run -p tametable-cli -- import-org <src> --out <new-dir>`. It refuses a non-empty destination.
- **Flake gotcha:** a new file in the repo is invisible to `nix develop`
  until git tracks it. Run `git add -N <file>` (this bit `flake.nix` itself).
- **pnpm gotcha:** `web/pnpm-workspace.yaml` exists only because pnpm 12's
  minimum-release-age guard needed an exclusion for a fresh Svelte release.
  It is harmless.

## Core invariants (keep them true)

- **IDs.**
  - A record id is the file basename: `characters/theano.md` → `theano`.
  - Sub-notes in a companion folder `<kind>/<id>/…/x.md` get the id `id/…/x`, the parent's kind, and `parent: id`.
  - Non-`.md` files in the companion folder are the parent's `attachments` (vault-relative paths).
  - Ids must be unique across the vault; a duplicate is reported and the first one wins.
- **Link resolution order:** exact id, then the id in any case, then a title or alias (case-insensitive).
  - It is implemented twice: `Vault::resolve` (Rust) and `resolve` in `web/src/lib/links.ts`.
  - **Change both together.**
- **Refs.**
  - Frontmatter keys listed in a kind's `refs` (scene: `next places characters items`, …) hold ids.
  - A value can be `id`, `"[[id]]"`, or for `next`, `{to: id, label: "…"}`.
  - The scene DAG is the set of `next` refs between top-level scenes.
- **Writes are surgical and atomic.**
  - `set_frontmatter_key` rewrites one top-level key in place. It writes the value as JSON, which is valid YAML flow, and leaves every other byte alone.
  - Never re-serialize the whole YAML: the user edits these files by hand.
  - All writes go through `atomic_write`: a temp file `.<name>.tametable-tmp`, then rename. The watcher ignores those temp files.
- **Conflicts.**
  - Every record has `hash`: the first 16 hex characters of blake3 over its content.
  - A `PUT` carries `base_hash`. The server returns 409 with `{conflict, text, hash}` if the file changed on disk.
  - The editor then shows a banner ("Take the disk version" / "Keep mine").
- **Rename** moves the file and its companion folder, then runs `rewrite_refs` over every record. That rewrites wikilinks anywhere, plus bare ids under any ref key (the union over all kinds). Titles are never touched.
- **Delete** moves the record and its companion folder to `.tametable/trash/<unix-ts>/`. Nothing is ever hard-deleted.
- **Reloads.** Every mutation, and every watcher event, triggers a full `Vault::reload()`. That's fine at this scale (about 50 records). Optimize only if a vault gets large.
- **API.**
  - Ids contain `/`, so the API takes ids as **query parameters** (`/api/record?id=police/audition`), not path segments.
  - Endpoints: `GET /api/records|config|graph/scenes|places|issues|backlinks?id=`; `GET|PUT|POST|DELETE /api/record`; `POST /api/record/{rename,move,field,attach}`; `GET /files/*` (raw vault files); `GET /ws`.
- **WebSocket.**
  - The server pushes `{"type":"changed","changed":[ids],"deleted":[ids]}`.
  - Clients may send `{"type":"focus","id"}`, which is re-broadcast. It is meant for an Emacs follow mode. The UI sends it but doesn't act on incoming ones yet.

## Frontend notes

- **The store** (`store.svelte.ts`) is the single source of UI state.
  - Panels register `store.focusers[panel]` so commands can move focus between them.
  - `store.pick(prompt, items)` and `await store.ask(prompt)` drive the palette (a fuzzy list, or a text prompt).
- **Keys.**
  - `installKeys()` handles `SPC` outside the editor. Inside CodeMirror, `vimsetup.ts` maps `<Space>` to the same `startLeader()`.
  - Commands live in one list in `commands.ts`, and which-key derives from it. Add commands there.
  - Window moves are `SPC w h/j/k/l`, because **browsers don't let pages intercept Ctrl+W**.
- **Vim registry.** The `Vim` object from `@replit/codemirror-vim` is a global singleton. Actions are defined once (`setupVim`); handlers that need the component go through `setVimHandlers`.
- **CodeMirror.**
  - Block widgets (inline images) **must** come from a `StateField`, not a ViewPlugin (`decor.ts`).
  - Link concealing is a ViewPlugin, refreshed with the `refreshLinks` effect when records change.
  - The `@lezer/highlight` `t.list` tag colors whole list items, not just the markers, so don't style it.
- **Editor.**
  - It autosaves 700 ms after the last change, and `:w` saves too.
  - Each record gets a fresh `EditorState`, so undo history is per record.
  - It saves before switching records if dirty, and reloads live on external changes when not dirty.
- **MapLibre 6** must be told where its worker is: `setWorkerUrl(import 'maplibre-gl/dist/maplibre-gl-worker.mjs?url')`. Without it, "Worker failed to load" errors appear in a production build.
  - Tiles are OSM raster from `tile.openstreetmap.org` (fine for personal use).
  - StreetView is a link-out URL, so no API key is needed.
- **Graph:** Cytoscape + `cytoscape-elk`, a layered layout, left to right, with acts as compound nodes. Cytoscape's typings need `as cytoscape.NodeSingular` casts for `.position()`.
- **TypeScript is pinned to ^6.** v7 is the Go port, and svelte-check doesn't support it yet.

## Org importer (Plérôme)

- The source is `~/documents/ttrpg/Nephilim/plerome`. It is **not** a git repo and must never be written to.
- Import into a new folder; the real vault target is `~/documents/ttrpg/Nephilim/plerome-vault`. Has the user created it yet? Ask before assuming.
- **Path conventions** (doc comment at the top of `import.rs`):
  - `persos/<n>/` → characters, and `pjs/<n>/` → pcs.
  - `scenes/acteN/K. name/` → a scene with `act: N` and `order: K`. Its main file is `desc.org` or `data.org`. Other text files become sub-notes; other files, attachments.
  - Unnumbered folders inside an act → places.
  - Loose `.org` files in an act → notes `acteN-<stem>`.
  - `journal.org` → its `Séance N` headings become `sessions/seance-N.md`, and the rest becomes `notes/journal.md`.
  - `handouts/*` → a handout record per file.
  - Hidden folders (`.agent-shell` transcripts) are skipped.
- **Link conversion.** Org links are swapped for placeholders, the text goes through pandoc (`-f org -t gfm --wrap=preserve`), then the placeholders become `[[id]]` or relative `![](<path>)` links.
- **Initial DAG:** every scene of order K links to every scene of the next order present in the same act. No cross-act edges.
- **Last result:**
  - 42 records and 48 attachments, with 0 issues and 0 unresolved links.
  - Act 1 runs intro → encheres → retour-a-la-demeure → {cabinet-d-avocats, chez-de-castelcerf, le-club-nazi, police} → {balizy, la-commanderie} → recuperation-de-la-plume.
  - Act 2 has no numbered scenes yet, so it is notes only. `tombeau_djeser/` (photos + a 3D HTML page) became `places/tombeau-djeser`.
- **Places need hand work.** The importer creates no places with coordinates; the user adds `geo` in the UI (`SPC m p`). Geocoding through Nominatim was proposed as opt-in only, because it sends addresses to a third party.

## Testing

- **Rust:** unit tests in `markdown.rs`, `config.rs` and `import.rs`, plus integration tests in `crates/tametable-core/tests/vault.rs`. The fixture vault deliberately includes a broken link, a stray file and bad frontmatter, so issue detection gets exercised.
- **Web unit tests:** `web/src/lib/links.test.ts` (vitest).
- **Browser smoke test:** `web/e2e/smoke.mjs`.
  - It **mutates the vault**, so run it on a fresh import (e.g. under the git-ignored `target/`). Usage is in its header.
  - It ran with 18/18 checks passing: finder, which-key, link conceal/follow/back, autosave with `[[` completion, live external reload, the conflict banner, create place + map pin, rename rewriting links, and no console errors.
- **Shell gotchas in this environment:**
  - The tool's safety check refuses `rm -rf "$VAR/…"`. Make fresh directories (`…-2`, `…-3`) instead of deleting them.
  - `pkill -f pattern` can match its own shell (exit 144). Prefer `fuser -k <port>/tcp`.

## Known gaps / TODO

- **Search:** no full-text search yet. `SPC s s` is not bound; it is planned with tantivy in M2.
- **Focus messages:** incoming `focus` WebSocket messages are ignored by the UI.
- **Place mini-map:** the planned mini-map in the place header was replaced by the main map flying to the place. The pin of the current place is draggable.
- **Move and rename limits:** moving sub-notes between parents, and renaming `campaign`, are not supported (they are rejected).
- **Import titles:** handout titles keep the raw file stem ("la plume"), and folders without accents give titles without accents ("Encheres").
- **Graph labels** get small on wide DAGs. `f` in the graph panel refits.
- **Security:** no auth. The server relies on binding to localhost; keep it that way.

## Working with this user

- Ask before committing or pushing. Branch first if on the default branch.
- They want to know their game perfectly, so tooling should help them write, not write for them. LLM features generate drafts and filler only.
- Their keyboard-first, Emacs/Doom habits are the north star for interaction design.
