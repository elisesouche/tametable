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
| `gd`, click | follow link; `C-o` / `C-i` back / forward |
| `SPC n n`, `SPC n c` | new record, new sub-note |
| `SPC r r/m/d` | rename (rewrites links), move kind, delete (to `.tametable/trash`) |
| `SPC w h/j/k/l` | move between panels; `SPC t t/i/g/m` toggle them |
| `SPC m p`, `SPC m s` | place the current place's pin by clicking the map, StreetView |
| `SPC c i` | vault issues |

The scene graph: `h/l` follow edges, `j/k` within a column, `Enter` opens.
The map: `n/p` cycles pins, `Enter` opens. The tree: `j/k`, `Enter`, `n r m d`.
