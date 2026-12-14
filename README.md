# Tametable

Software for prepping an RPG campaign, both the overall flow and individual
sessions.

## My current workflow

### Data

All the relevant data is kept in Org file in an architecture looking like this

```
 .
├──  handouts
│   ├──  articles_jounaux.odt
│   ├──  'Business Card Théano.png'
│   ├──  'la plume.png'
│   └──  'la plume mieux.png'
├──  persos
│   └──  theano
│       └──  desc.org
├──  pjs
│   ├──  ambres
│   │   ├──  Fiche_perso_Ambre.pdf
│   │   └──  notes.org
│   ├──  helder
│   │   ├──  nephilim.pdf
│   │   └──  notes.org
│   ├──  iwan
│   │   ├──  notes.org
│   │   └──  'personage nephilim.pdf'
│   ├──  louwen
│   │   ├──  notes.org
│   │   └──  science_occulte.org
│   └──  overview.org
├──  scenes
│   ├──  acte1
│   │   ├──  '1. intro'
│   │   ├──  '2. encheres'
│   │   ├──  '3. retour a la demeure'
│   │   ├──  "4. cabinet d'avocats"
│   │   ├──  '4. chez de castelcerf'
│   │   ├──  '4. le club nazi'
│   │   ├──  '4. police'
│   │   ├──  '5. balizy'
│   │   ├──  '5. la commanderie'
│   │   ├──  '6. récupération de la plume'
│   │   └──  timeline.org
│   └──  acte2
│       ├──  tombeau_djeser
│       ├──  piste_egypte.org
│       ├──  pistes.org
│       ├──  plan.org
│       └──  plan_CLAUDE.org
├──  campagne.org
├──  canon.md
├──  description.md
└──  journal.org
```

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
on Nephilim. By the way, you can find the Nephilim stuff
[here](~/documents/ttrpg/Nephilim).

It should allow LLM integration.

## Tech stack

I'd prefer data to be kept in text files that can easily be used without this
app.

## Building it

To test it, we should import the [campaign I'm
currently](~/documents/ttrpg/Nephilim/plerome).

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

### Vault layout

`campaign.md` at the root, then one folder per kind: `scenes/ places/
characters/ pcs/ factions/ items/ sessions/ notes/ handouts/`. A record is
`<kind>/<id>.md`; its optional folder `<kind>/<id>/` holds attachments and
sub-notes. Links are `[[id]]` or `[[id|text]]`. Scenes chain with
`next: [other-scene]` in the frontmatter; places carry `geo: [lat, lon]`.

### Keys

Vim in the editor (`jk` leaves insert mode, `:w` saves; edits also autosave).
`SPC` opens the command menu everywhere (Doom-style, with a which-key popup):

| Keys | |
|---|---|
| `SPC SPC`, `SPC f f` | find record (`SPC f s/p/c/j/n/e/h`: by kind) |
| `M-x`, `SPC :` | run any command by name |
| `gd`, click | follow link; `C-o` / `C-i` back / forward |
| `SPC n n`, `SPC n c`, `SPC n s` | new record, new sub-note, new scene after this one |
| `SPC r l` | link this scene to a next scene |
| `SPC r r/m/d` | rename (rewrites links), move kind, delete (to `.tametable/trash`) |
| `SPC w h/j/k/l` | move between the left pane, the editor and the panel under it |
| `SPC [`, `SPC ]` | previous / next tab of the left pane (Records, Scenes, Graph, Map) |
| `SPC o t/s/g/m/e/b/l` | open records, scenes, graph, map, editor, backlinks, local graph |
| `SPC t t`, `SPC t b`, `SPC t l` | toggle the left pane, the backlinks panel, the local graph panel |
| `SPC m a`, `SPC m g` | search an address (OpenStreetMap) / use the `address` field, and set the location |
| `SPC m m`, `SPC m p`, `SPC m s` | show this record on the map, place its pin by clicking the map, StreetView |
| `SPC c i` | vault issues |

The layout: the editor sits top right, with a toggleable panel under it
(backlinks and outline, or the local graph); everything else is a tab of the
left pane. Drag the dividers to resize; the layout is remembered.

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
`j/k`, `Enter`, `n r m d`.

#### Outline editing (org-mode style)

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
| `TAB` / `S-TAB` in insert mode | indent / outdent the list item |
| `RET` | on a task item, toggle `[ ]` / `[x]`; on a link, follow it |
| `SPC s i` | jump to a heading of this record |
| `SPC e …` | the same from the leader / `M-x`, plus `SPC e x` (add or toggle a checkbox), `SPC e -` (cycle the list bullet), `SPC e *` (turn a line or item into a heading and back) |

Ordered lists renumber themselves after a move, and folds are remembered per
record while the app is open. `Enter` in insert mode continues a list.

The finders match like Emacs' orderless: space-separated terms in any order,
accents and case ignored, regexps allowed; `!x` excludes, `=x` is literal,
`~x` is flex.
