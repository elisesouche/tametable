# Tametable: notes for agents

A GM tool, an "Obsidian for tabletop RPG campaigns". A local Rust server
indexes a **vault** of Markdown files. A browser UI provides a vim editor, a
scene DAG, a map and fuzzy finders. The README holds the user's original
requirements and the usage docs. The approved plan is in
`~/.claude/plans/plan-this-project-zesty-flask-of-c6d05869-9e5f-46f4-866f-3444f8d72224.md`.

**Status (2026-12-14):** milestone 1 is done and verified (core, server, UI), plus QoL work since (outline editing, desktop app,
recent records, link previews, unlinked mentions). Work lands on `master`; the user decides when to commit and push.
Next under discussion: a session journal (`SPC n j`) and a campaign status (e.g. Nephilim's effet RK).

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
crates/tametable-cli      the `tametable` binary: init | serve | check | rename
web/                      Svelte 5 + TS + Vite 8
  src/lib/store.svelte.ts global state (runes): records, graph, places,
                          current record, history, panels, palette, WebSocket
  src/lib/commands.ts     command registry + SPC leader + which-key + global keys
  src/lib/links.ts        pure link and path helpers (unit-tested in links.test.ts)
  src/lib/outline.ts      pure org-style outline over Markdown lines: headings + list
                          items as one tree, structure edits (outline.test.ts)
  src/lib/cm/             CodeMirror: wikilinks.ts, decor.ts (images, frontmatter),
                          vimsetup.ts (global Vim actions), outline.ts (folding,
                          outline motions and keys), theme.ts
  src/components/         App (layout), Editor, RecordHeader, Info (backlinks),
                          Tree, Graph (scene DAG), RecordGraph (record graph,
                          also the local graph), Map, Palette, WhichKey
  e2e/smoke.mjs           Playwright browser smoke test (see Testing)
  e2e/outline.mjs         Playwright test of the outline keys (on a fresh vault)
```

## Environment and commands

NixOS: cargo and node are **not** on PATH. Prefix commands with
`nix develop -c …` from the repo root. Use `nix develop .. -c` from `web/`.

- **Run tests:**
  - `nix develop -c cargo test --workspace`
  - `nix develop -c cargo clippy --workspace --all-targets` (kept warning-free)
  - `nix develop -c cargo fmt --all`
  - In `web/`: `nix develop .. -c pnpm test`, `pnpm check` (svelte-check, kept at 0 errors and 0 warnings) and `pnpm build`
- **Tasks:** the `justfile` is the entry point (`just` lists them): `serve [vault] [port]`, `desktop [vault]`, `dev <vault>` (Vite + debug server), `web`, `test`, `fmt`, `e2e <vault>`. `bin/tametable [vault] [port]` is a shim for `just serve` that enters `nix develop` (`NO_OPEN=1` skips the browser).
- **Launch (`just serve`):** builds the UI and server, serves, opens the browser, or switches the vault of a server already running. No vault means the last one (`Recents` in core, `~/.config/tametable/vaults.json`).
- **Switch vault at runtime:** `GET /api/vaults`, `POST /api/vault/open {path, create?}` swap the served vault and restart the watcher; clients get a `{"type":"vault"}` WS message and reload. UI: `SPC v v`.
- **Desktop app** (`crates/tametable-desktop`, Tauri 2): the same server in-process on `127.0.0.1:7711` (random port if taken; fixed so localStorage survives), UI baked in via the server's `embed-ui` feature (`web/dist` must be built first), shown in a webview.
  - **Not a workspace member** (own `[workspace]`, own `target/` and `Cargo.lock`), so `cargo test --workspace` doesn't need webkit. Build: `pnpm --dir web build`, then `cd crates/tametable-desktop && nix develop ../.. -c cargo build --release`. Binary: `target/release/tametable-desktop [vault]`. Bundles (deb/AppImage) need `cargo-tauri`; not set up.
  - Start: argument, else the last vault, else **no vault**: the server runs with `Vault::empty()` (also for `tametable serve` with no recents), a `require_vault` middleware answers 409 `{no_vault}` to everything except `/ws`, `/api/vaults`, `/api/vault/open`, `/api/geocode`, and the UI (`store.noVault`) opens the `SPC v v` finder by itself. There is no separate welcome page. External links and `target=_blank` open in the system browser.
  - The flake shell carries webkitgtk_4_1 etc. On Wayland, `WEBKIT_DISABLE_DMABUF_RENDERER=1` may be needed.
  - Not checked by hand: the Tauri window itself (the empty-start flow was checked in headless Chromium against the same server).
- **Serve:** `cargo run -p tametable-cli -- serve [vault] [--port 7700]`.
  - It binds **127.0.0.1 only**.
  - It serves `web/dist`, located through a compile-time path to the repo.
  - For UI work, run `pnpm --dir web dev`; Vite proxies `/api`, `/files` and `/ws` to :7700.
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
  - **Change both together.** Both go through lookup tables: `Vault`'s private `Index` (rebuilt by every `reload`, which also holds the backlinks), and in the UI an index cached per `store.byId` map (a `WeakMap`). So never mutate `Vault::records` or `store.byId` in place: reload, or derive a new map.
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
- **Reloads.** Every mutation, and every watcher event, triggers a full `Vault::reload()`. That's fine at this scale (about 50 records). Optimize only if a vault gets large. A broken `config.toml` keeps the last good config and reports `Issue::ConfigError`.
- **API.**
  - Ids contain `/`, so the API takes ids as **query parameters** (`/api/record?id=police/audition`), not path segments.
  - Endpoints: `GET /api/records|config|graph/scenes|graph/links|places|issues|backlinks?id=|mentions?id=`; `GET|PUT|POST|DELETE /api/record`; `POST /api/record/{rename,move,field,attach,link-mention}`; `GET /files/*` (raw vault files); `GET /ws`.
- **WebSocket.**
  - The server pushes `{"type":"changed","changed":[ids],"deleted":[ids],"renamed"?:{old:new}}`. API mutations (create, delete, rename, move, field, link-mention) broadcast their own diff (`announce`; handlers wrap the write in `mutate()`), because they reload the vault themselves and the watcher event that follows finds nothing changed: without it, open editors never reload a record the API wrote. `PUT` (editor saves) does not announce, so the saving editor does not race its own write.
  - Clients may send `{"type":"focus","id"}`, which is re-broadcast. It is meant for an Emacs follow mode. The UI sends it but doesn't act on incoming ones yet.

## Frontend notes

- **The store** (`store.svelte.ts`) is the single source of UI state.
  - Panels register `store.focusers[panel]` so commands can move focus between them.
  - `store.pick(prompt, items)` and `await store.ask(prompt)` drive the palette (a fuzzy list, or a text prompt).
- **Layout** (from the user's mockup): left pane = tabs `tree scenes graph map` (`store.layout.tab`); right = the editor over a toggleable panel, `backlinks` (Info) or `local` (RecordGraph local), `store.layout.side`. `store.focus(p)` reveals the panel. Split fractions and toggles persist in localStorage (`tametable.layout`). Hidden tabs stay mounted (`display: none`), so cytoscape/maplibre components must relayout or refit when their size goes from 0 (ResizeObserver).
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
  - No `basicSetup`: the extensions are listed by hand in `Editor.svelte`. The vim plugin hides the native selection, so `drawSelection()` is **required** (without it nothing shows a selection). Markdown is GFM (`markdownLanguage`).
  - Vim's unnamed register is mirrored to the system clipboard (`syncClipboard` in `vimsetup.ts`), like Doom's evil.
- **Outline (org-mode style)**, keys in the README.
  - Structure lives in `lib/outline.ts`, pure and line-based like `markdown.rs`: frontmatter and fenced code are opaque; an item's subtree is the lines indented past its bullet (plus lazy continuations); a node's `end` excludes trailing blank lines, so moves keep separators in place. Edits return the whole new line array + cursor; `cm/outline.ts` `apply()` turns it into one minimal change.
  - Folds are our own `foldEffect` ranges (`codeFolding()` for the state and the `…` placeholder), not lang-markdown's fold service. A fold runs from the end of the node's first line to the end of its subtree. Folds are keyed by node text (`nodeKey`): `apply()` refolds what an edit touched, and `Editor.svelte` keeps keys per record id (memory only).
  - Normal-mode keys are vim mappings (`setupOutlineVim`, mapped after vim's defaults, so they win: `gj/gk` are org sibling moves, not display lines; plain `j/k` move by display lines in normal/visual, like evil's visual-line-mode, while `dj`/`yk`… stay linewise via vim's operatorPending context (`vimsetup.ts`); `<CR>` and `<Tab>` are dwim). Insert-mode keys are a `Prec.highest` CM keymap. Leader/M-x commands reach the editor through `setOutlineView` / `onEditor`.
  - `SPC m` is the map, so the outline leader prefix is `SPC e`; heading jump is `SPC s i` (Doom's imenu).
- **MapLibre 6** must be told where its worker is: `setWorkerUrl(import 'maplibre-gl/dist/maplibre-gl-worker.mjs?url')`. Without it, "Worker failed to load" errors appear in a production build.
  - Tiles are OSM raster from `tile.openstreetmap.org` (fine for personal use).
  - StreetView is a link-out URL, so no API key is needed.
- **Finders** (palette, `[[` completion) use `lib/orderless.ts` (unit-tested): Emacs orderless semantics, accent/case folding, `!` `=` `~` dispatchers. `fuzzysort` is no longer imported (still in package.json).
- **Unlinked mentions** (`markdown::mentions`, `Vault::unlinked_mentions` / `link_mention`): title and aliases (≥ 3 chars), whole words, case- and accent-folded, outside frontmatter, code, wikilinks and link destinations; records that already link to the target are skipped. Mentions carry byte offsets; `link-mention` re-checks that the range is still a mention (else 409 conflict). Files are read on each request: fine at this scale.
- **Link previews** (`cm/preview.ts`): a `hoverTooltip` plus a `K`-pinned tooltip (`StateField`, closed by any move, edit or `Esc`); records fetched through `api.record`, cached by hash. `links.ts` `excerpt` / `plainText` are the pure parts.
- **Recent records** (`SPC ,`, `SPC f r`): `store.recent`, MRU, in localStorage per vault path (`tametable.recent:<path>`), remapped on renames.
- **Commands:** `M-x` (any focus) and `SPC :` open `commandPalette()`, built from the same `commands()` list as which-key.
- **Theme: Modus Operandi**, the user's Emacs theme (`doom-theme 'modus-operandi`, default palette). Colours are CSS variables in `app.css`, each commented with its Modus name; keep to that palette. Exceptions with literal hex values: the kind colours in `RecordGraph.svelte` and the map pins in `Map.svelte`. Fonts follow their Emacs config (JetBrainsMono Nerd Font; Latin Modern Sans, not installed, falls back).
- **Graph:** Cytoscape + `cytoscape-elk`, a layered layout, top to bottom (`j/k` follow edges, `h/l` move along a row), with acts as compound nodes. Cytoscape's typings need `as cytoscape.NodeSingular` casts for `.position()`.
  - Graph effects must track only the graph data and call `untrack(render)`: `render()` reads `store.current`, and re-rendering on navigation relaid the scene DAG out on every click (it jumped to a corner). Both graphs also skip relayout when their elements are unchanged (autosaves refresh the store).
- **TypeScript is pinned to ^6.** v7 is the Go port, and svelte-check doesn't support it yet.

## The Plérôme vault

The Org importer was removed. `~/documents/ttrpg/Nephilim/plerome-vault` was written by hand (by Claude) from the Org sources in `~/documents/ttrpg/Nephilim/plerome` (not a git repo; never write to it).

- Original wording kept; only Org→Markdown syntax changed. Content was split into records and linked with `[[id]]` and ref keys.
- Act 1 scenes form a DAG, with labelled `next` edges.
- Material that Claude had written in the sources (canon notes, design dossier, Act 2 plan and Egypt brainstorm, the Clos Bataille proposal, the guest list) was removed from the vault at the user's request. It sits in `.tametable/trash/` of the vault.
- **Locations:** a place is `address` (text) + `geo: [lat, lon]`. Any record kind may carry `geo`; `/api/places` returns every located record with its `kind`, and the map colours pins by kind (`lib/kinds.ts`). Every place except `appartement-de-castelcerf` (no address in the sources) has an address, and `geo` was filled with `tametable geocode`.

## Testing

- **Rust:** unit tests in `markdown.rs` and `config.rs`, plus integration tests in `crates/tametable-core/tests/vault.rs`. The fixture vault deliberately includes a broken link, a stray file and bad frontmatter, so issue detection gets exercised.
- **Web unit tests:** `web/src/lib/{links,orderless,outline}.test.ts` (vitest).
- **Outline browser test:** `web/e2e/outline.mjs` (32 checks: motions, folding, structure edits, leader commands, folds kept per record). It writes `notes/plan.md`; run it on a vault made with `tametable init` (usage in its header).
- **Browser smoke test:** `web/e2e/smoke.mjs`.
  - It **mutates the vault**, so run it on a copy of the vault (e.g. under the git-ignored `target/`). Usage is in its header.
  - It ran with 18/18 checks passing: finder, which-key, link conceal/follow/back, autosave with `[[` completion, live external reload, the conflict banner, create place + map pin, rename rewriting links, and no console errors.
- **Shell gotchas in this environment:**
  - The tool's safety check refuses `rm -rf "$VAR/…"`. Make fresh directories (`…-2`, `…-3`) instead of deleting them.
  - `pkill -f pattern` can match its own shell (exit 144). `fuser` is not installed; use `nix shell nixpkgs#psmisc -c fuser -k <port>/tcp`. The tool's safety check may also refuse killing processes: then use a fresh port and ask the user to stop the old server.

## Known gaps / TODO

- **Search:** no full-text search yet. `SPC s s` is not bound; it is planned with tantivy in M2.
- **Focus messages:** incoming `focus` WebSocket messages are ignored by the UI.
- **Place mini-map:** the planned mini-map in the place header was replaced by the main map flying to the place. The pin of the current place is draggable.
- **Geocoding** goes through OpenStreetMap Nominatim, the only outbound call besides map tiles. It sends the query text only, runs when the user asks (`SPC m a` search, `SPC m g` from the `address` field, or `tametable geocode <vault> [--force] [--dry-run]`), at most 1 request per second, with an in-memory cache. The code is `crates/tametable-server/src/geocode.rs`; `GET /api/geocode?q=` serves the UI.
- **Move and rename limits:** moving sub-notes between parents, and renaming `campaign`, are not supported (they are rejected).
- **Graph labels** get small on wide DAGs. `f` in the graph panel refits.
- **Security:** no auth. The server relies on binding to localhost; keep it that way.

## Working with this user

- Ask before committing or pushing. Branch first if on the default branch.
- They want to know their game perfectly, so tooling should help them write, not write for them. LLM features generate drafts and filler only.
- Their keyboard-first, Emacs/Doom habits are the north star for interaction design.
