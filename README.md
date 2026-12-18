# Tametable

Software for prepping an RPG campaign, both the overall flow and individual
sessions.

## My current workflow

### Data

All the relevant data is kept in Org files.

I keep most things in Org files
- An overview of the campaign's background
- An overview of how it will play
- A journal of everything that happened in the game so far
- Detailed data about scenes, places, characters 

Then I also keep the players' character sheets and other data, and artifacts to
hand out to them.

### Planning

I need access to rule books, extensions, and other material, both in a form
readable for humans (the original game book pdfs) and a form readable for
agents. This data would benefit from being synthesized in the website forms
available for famous games like DnD.
    
I often use a map to place things in the real world, since Nephilim, the game I
DM, takes place in this setting. I also use StreetView. For games in fictional
worlds, custom maps should be usable (but that's a feature for the future).

I rely on LLMs for generating background filler content (such as secondary
NPCs). Also for debating ideas for the actual content of the campaign. However I
write content myself to ensure I know my game perfectly.

## Desired features

Main UI should have 
- a panel for writing content. I need vi bindings for writing! It should be easy
  to navigate by clicking hyperlinks. With dedicated records for every place,
  character, scene
- a tree/DAG view showing the campaign's narrative flow, made of atomic scenes
- a panel for a map view of the world, with clickable pins. 
- a way to browse the game rules and background.

Everything should be navigable with the keyboard and fuzzy finders, I am used to
Emacs (which could perhaps be used!).

Each kind of record/card/sheet would have specific features: for instance,
places would have a map (or even a 3D view), again with links to more precise
records such as the scene happening there.

It should be designed to accomodate game agnosticity, but for now we will focus
on Nephilim.

It should allow LLM integration.

## Tech stack

I'd prefer data to be kept in text files that can easily be used without this
app.

## Using it

Everything runs from the Nix dev shell (`nix develop`, or `direnv allow`).

```sh
# build the UI once, then serve on http://127.0.0.1:7700
pnpm --dir web install && pnpm --dir web build
cargo run -p tametable-cli -- serve ~/documents/ttrpg/Nephilim/plerome-vault

# fill `geo` from each place's `address` (sends the address text to OpenStreetMap Nominatim)
cargo run -p tametable-cli -- geocode ~/documents/ttrpg/Nephilim/plerome-vault --dry-run

# report broken links, layout problems, scene cycles
cargo run -p tametable-cli -- check ~/documents/ttrpg/Nephilim/plerome-vault
```

`bin/tametable [vault]` does all of this in one go: it builds what is stale,
starts the server and opens the browser. With no argument it reopens the last
vault (kept in `~/.config/tametable/vaults.json`). `SPC v v` in the UI switches
vault (recent list, open a folder, or create a new vault). Symlink the script
into your `PATH` to run it from anywhere.

For UI work, keep `serve` running and use `pnpm --dir web dev` (Vite proxies to :7700).

### Books: the library

A game's books (rules, lore, scenarios) are declared once in a *library
manifest*, `library.toml`, which every vault of that game points at with
`library = "../library.toml"` in `.tametable/config.toml`:

```toml
name = "Nephilim Légende"
strip = ['^- \S+@\S+ - \d{8}/']   # regexps: lines dropped from every page (watermarks…)

[[book]]
id = "quintessence"               # used in citations: [[book:quintessence#42]]
title = "Quintessence (Livre 0)"
path = "bouquins (arthur)/livre_0_v3_avec_scenario.pdf"   # relative to library.toml
kind = "rules"                    # rules | lore | scenario | aid
page_offset = 0                   # printed page = PDF page − offset (display only)
# format = "pdf" | "images" (a folder of scans) | "text" (md/txt) | "command"
# command = ["my-extractor", "{path}"]   # prints JSON lines {"loc", "text"}
```

```sh
tametable library init ~/documents/ttrpg/Nephilim   # starter manifest listing every PDF
tametable library index <vault>    # extract (pdftotext) and index; incremental
tametable library check <vault> -v # pages per book, and those extraction got wrong
tametable library search "pesée de Maât" --target <vault>
```

Extraction keeps one *unit* per page (per heading for text sources), with the
wrapped lines of the PDF joined into paragraphs. A quality gate flags pages
whose text is missing or garbled (scans, broken text layers) and **tesseract**
(French + English) reads those during extraction. A page still unreadable
after that is listed by `library check`. The extracted text lives in the cache
(`~/.cache/tametable/library/`); search is local and French-aware (stemming,
accents and stop words ignored). Nothing here calls an LLM.

The contents of a book (its *sections*) come from `library/<book>/sections.json`
next to the manifest when you wrote one (`[{"title", "start", "level"}]`, `start`
being a page), else from the PDF's outline, else from the headings of a text
source. Every section is one document in the app (at most 15 pages; longer ones
are split in parts).

```toml
# ~/.config/tametable/settings.toml
[library]
# Tesseract's command line is the default; {image} is replaced.
# ocr = ["tesseract", "{image}", "-", "-l", "fra+eng"]
# The PDF viewer behind `SPC l o`; {file} and {page} are replaced.
# Default: the first of zathura, evince, okular, else xdg-open.
# viewer = ["zathura", "--page={page}", "{file}"]

[chat]
# argv; {cwd} and {title} are replaced, the claude command line is appended.
# Default: $TERMINAL, else the first of kitty, ghostty, foot, alacritty, wezterm, xterm.
terminal = ["kitty", "--directory", "{cwd}", "--title", "{title}", "--"]
```

In the UI, a book section opens in the editor **like a record**: read-only, with
the same theme, vim motions, outline folding (`SPC s i` jumps to a heading),
back/forward, recent records and URL. The printed page number shows in the
margin at the start of each page, the header shows the page under the cursor,
and the panel below lists the records citing the section. `SPC f b` finds a
section, `SPC s r` searches the books' text and opens the hit at its page,
`SPC l n` / `SPC l p` step through the sections, `SPC l s` searches the current
book, `SPC l y` copies a citation of the page, `SPC l o` opens the PDF at that
page in your viewer. Cite a page anywhere as `[[book:<id>#<page>]]`: the editor
shows it as "§ Title p. 42", `gd` opens the section there and `K` previews the
page.

The **Library** tab lists the books by kind, then their sections (`RET` opens,
`TAB` folds, `/` and `s` search, `y` cites, `o` opens the PDF). It runs the
indexing, a key away (listed at its bottom): `i` re-indexes what changed, `I`
extracts every book again (OCR included). A progress panel shows under the list while a build runs (also the one at
start-up): the phase, books done, elapsed time, and for each book being read its
step, with OCR page counts. `tametable library index` prints the same on stderr.
The log shows too; `x` stops a running task (books already extracted are kept)
or hides the log.

### Chatting with Claude about the campaign

`SPC o c` opens Claude Code in a terminal, in the vault, about the current
record (with an optional first question); `SPC o C` continues the last chat.
Claude is read-only there: its only tools are Read, Grep, Glob and Tametable's
MCP server (`tametable mcp <vault>`: records with their links and backlinks, the
scene graph, the books: their contents, search and pages). It cites books and records
as links you can follow. Its persona is the vault's `.tametable/assistant.md`.

To use the MCP server from any Claude Code session:
`claude --mcp-config '{"mcpServers":{"tametable":{"command":"tametable","args":["mcp","<vault>"]}}}'`.

### Vault layout

`campaign.md` at the root, then one folder per kind: `scenes/ places/
characters/ pcs/ factions/ items/ sessions/ notes/ handouts/`. A record is
`<kind>/<id>.md`; its optional folder `<kind>/<id>/` holds attachments and
sub-notes. Links are `[[id]]` or `[[id|text]]`. Scenes chain with
`next: [other-scene]` in the frontmatter; places carry `geo: [lat, lon]`.

**Templates.** A new record of a kind starts from `.tametable/templates/<kind>.md`
when that file exists (`character.md`, `scene.md`…): its frontmatter keys are
kept and its `title` set, and `{{title}}` and `{{date}}` (today, `YYYY-MM-DD`)
are replaced in its text. For instance:

```markdown
---
title: x
factions: []
places: []
---

# {{title}}

## Apparence

## Ce qu'il veut
```

### Keys

Vim in the editor (`jk` leaves insert mode, `:w` saves; edits also autosave).
`SPC` opens the command menu everywhere (Doom-style, with a which-key popup;
`DEL` goes back up a level, `ESC` or `C-g` quits):

| Keys | |
|---|---|
| `SPC SPC`, `SPC f f` | find record (`SPC f s/p/c/j/n/e/h`: by kind; `#tag` matches tags) |
| `SPC f t` | find records by tag |
| `SPC s s` | search the records' text; a hit opens at its line |
| `SPC ,`, `SPC f r` | recent records, most recent first (`SPC , RET` goes back to the previous one) |
| `M-x`, `SPC :` | run any command by name |
| `gd`, click | follow link (`[[id#heading]]` lands on the heading); `C-o` / `C-i` back / forward |
| `K`, hover | preview a link: its title, kind and the start of its text (`ESC` or any move closes it) |
| `[[` (insert) | link completion: `C-n` / `C-p` move, `TAB` or `RET` accepts, `ESC` closes and leaves insert mode |
| `SPC n n`, `SPC n c`, `SPC n s` | new record, new sub-note, new scene after this one |
| `SPC r l` | link this scene to a next scene |
| `SPC r r/m/d` | rename (rewrites links), move kind, delete (to `.tametable/trash`) |
| `SPC w h/j/k/l` | move between the left pane, the editor and the panel under it |
| `SPC [`, `SPC ]` | previous / next tab of the left pane (Records, Scenes, Graph, Map, Library) |
| `SPC o t/s/g/m/r/e/b/l` | open records, scenes, graph, map, library, editor, backlinks, local graph |
| `SPC s r`, `SPC f b` | search the books, find a book section |
| `SPC l n/p/s/f/y/o` | next / previous section, search this book, its sections, copy a citation, open the PDF |
| `SPC o c`, `SPC o C` | chat with Claude about this record, continue the last chat |
| `SPC t t`, `SPC t b`, `SPC t l` | toggle the left pane, the backlinks panel, the local graph panel |
| `SPC m a`, `SPC m g` | search an address (OpenStreetMap) / use the `address` field, and set the location |
| `SPC m m`, `SPC m p`, `SPC m s` | show this record on the map, place its pin by clicking the map, StreetView |
| `SPC c i` | vault issues |

The layout: the editor sits top right, with a toggleable panel under it
(backlinks, unlinked mentions and outline, or the local graph); everything else is a tab of the
left pane. Drag the dividers to resize; the layout is remembered.

Unlinked mentions: the backlinks panel lists the plain-text occurrences of the
record's title or aliases (3 characters or more; case and accents ignored) in
records that don't link to it yet; `link` turns one into `[[id]]`, or
`[[id|text]]` when the text differs from the title. Click a mention's text, or a
heading of the outline, to open the record there. The footer says `offline`
while the server is unreachable; the UI catches up by itself when it is back.

The scene graph flows top to bottom: `j/k` follow edges, `h/l` within a row, `Enter` opens, `a` adds
a scene after the selected one, `c` links the selected scene to another.
With the mouse, drag a scene onto another to link them, or onto empty space to
create a scene after it. Click a link to delete it (`x`) or to insert a new scene
into it (`i`).
The record graph and local graph: `n/p` walk the current record's neighbours,
`Enter` opens, `f` fits, `c` centres; `+/-` change the local graph's depth.
The map: any record with a `geo` gets a pin in its kind's colour; hover for details,
names show from zoom 12. `n/p` cycles pins, `Enter` opens. The ⌖ next to an
address or a located ref in the record header shows it on the map. The tree:
`j/k`, `g/G` (top / bottom), `Enter`, `n r m d`.

#### Outline editing (org-mode style)

In the editor, `j/k` move by screen lines on wrapped text, like Emacs's
`visual-line-mode` under evil; after an operator (`dj`, `yk`…) they still act
on whole lines.

Headings and list items behave like Org outlines, with Doom's evil-org keys
(normal mode unless noted; `M-` is Alt):

| Keys | |
|---|---|
| `TAB` | on a heading or list item: fold → children → subtree (elsewhere: forward, like `C-i`) |
| `S-TAB` | whole record: overview → contents (all headings) → show all |
| `za` `zc` `zo` `zO` `zR` `zM` | toggle, close, open, open recursively, open all, close all |
| `]h` / `[h` | next / previous visible heading |
| `gj` / `gk`, `gh` / `gl` | next / previous sibling (heading or item), parent / first child |
| `M-h` / `M-l` (also insert) | promote / demote a heading, outdent / indent an item with its children |
| `M-H` / `M-L` | promote / demote a heading's whole subtree |
| `M-k` / `M-j` (also insert) | move a subtree or item (with its children) past its sibling; elsewhere, the line |
| `C-RET` / `C-S-RET` (also insert) | new heading or item below the subtree / above, in insert mode (`M-RET` too) |
| `TAB` / `S-TAB` in insert mode | indent / outdent the list item (unless a completion popup is open) |
| `RET` | on a task item, toggle `[ ]` / `[x]`; on a link, follow it |
| `SPC s i` | jump to a heading of this record |
| `SPC e …` | the same from the leader / `M-x`, plus `SPC e x` (add or toggle a checkbox), `SPC e -` (cycle the list bullet), `SPC e *` (turn a line or item into a heading and back) |

Ordered lists renumber themselves after a move, and folds are remembered per
record while the app is open. `Enter` in insert mode continues a list.

The finders match like Emacs' orderless: space-separated terms in any order,
accents and case ignored, regexps allowed; `!x` excludes, `=x` is literal,
`~x` is flex.
