// Commands and their Doom-style leader bindings (SPC …).
import { api, ApiError } from './api';
import { markRanges, nextTarget, resolve, streetViewUrl } from './links';
import * as outline from './cm/outline';
import { bookPosition, copyCitation, findSection, openExternal, searchLibrary, stepSection } from './library';
import { isSide, isTab, setHashId, SIDES, store, type Panel, type PaletteItem } from './store.svelte';
import type { Summary } from './types';

export interface Command {
  keys: string; // e.g. "f f", after SPC
  label: string;
  run: () => void | Promise<void>;
}

const KIND_KEYS: Record<string, string> = {
  scene: 's', place: 'p', character: 'c', pc: 'j', faction: 'a',
  item: 'i', session: 'e', note: 'n', handout: 'h',
};

function recordItem(r: Summary): PaletteItem {
  return {
    label: r.title,
    hint: r.parent ? `${store.kindLabel(r.kind)} › ${store.byId.get(r.parent)?.title ?? r.parent}` : store.kindLabel(r.kind),
    search: [r.id, ...r.aliases].join(' '),
    run: () => store.open(r.id),
  };
}

export function findRecord(kind?: string) {
  const items = store.records.filter((r) => !kind || r.kind === kind).map(recordItem);
  store.pick(kind ? `Find ${store.kindLabel(kind).toLowerCase()}` : 'Find record', items);
}

/** Records opened lately, most recent first; the first one is the previous record, like Doom's `SPC ,`. */
export function recentRecords() {
  const items = store.recent
    .filter((id) => id !== store.current)
    .map((id): PaletteItem | null => {
      const r = store.byId.get(id);
      if (r) return recordItem(r);
      // a section of a book opened lately
      const d = store.bookSections.has(id) ? store.describe(id) : null;
      return d ? { label: d.title, hint: d.hint, search: id, run: () => store.open(id) } : null;
    })
    .filter((i): i is PaletteItem => !!i);
  store.pick('Recent records', items);
}

/** The id of the open record; says so (and gives null) when a book section is open instead. */
function recordId(): string | null {
  if (store.current && store.byId.has(store.current)) return store.current;
  store.notify('This is a book section, not a record');
  return null;
}

async function guard(f: () => Promise<void>) {
  try {
    await f();
  } catch (e) {
    store.notify(e instanceof ApiError ? e.message : String(e));
  }
}

/** Create a record (of a kind, or as a sub-note of `parent`), then open it in the editor. */
export function createAndOpen(args: { kind?: string; parent?: string; title: string }) {
  return guard(async () => {
    const { id } = await api.create(args);
    await store.refresh();
    store.open(id);
    store.focus('editor');
  });
}

/** Pick a kind in the finder, then run `then` with it. */
function pickKind(prompt: string, then: (kind: string) => void | Promise<void>) {
  store.pick(
    prompt,
    (store.config?.kind ?? []).map((k) => ({ label: k.label, hint: k.name, run: () => then(k.name) })),
  );
}

export function newRecord(kind?: string) {
  const create = async (k: string) => {
    const title = await store.ask(`New ${store.kindLabel(k).toLowerCase()}: title`);
    if (title) await createAndOpen({ kind: k, title });
  };
  if (kind) return create(kind);
  pickKind('New record: kind', create);
}

/** Offer to create the record a broken link points to, titled after the link. */
export function createLinkTarget(target: string) {
  pickKind(`"${target}" does not exist. Create it as…`, (kind) => createAndOpen({ kind, title: target }));
}

export async function newChild() {
  const parent = recordId();
  if (!parent) return;
  const title = await store.ask(`New sub-note of ${store.byId.get(parent)?.title}: title`);
  if (title) await createAndOpen({ parent, title });
}

export async function renameRecord(id = recordId()) {
  if (!id || id === 'campaign') return;
  const last = id.split('/').pop()!;
  const next = await store.ask(`Rename id of ${store.byId.get(id)?.title} (links are rewritten)`, last);
  if (!next || next === last) return;
  await guard(async () => {
    const r = await api.rename(id, next);
    await store.refresh();
    if (store.current === id) store.open(r.id, false);
    store.notify(`Renamed to ${r.id}: ${r.rewrites} link(s) rewritten`);
  });
}

export function moveRecord(id = recordId()) {
  if (!id || id === 'campaign' || store.byId.get(id)?.parent) return;
  pickKind(`Move ${store.byId.get(id)?.title} to kind`, (kind) =>
    guard(async () => {
      await api.move(id, kind);
      await store.refresh();
      store.notify(`Moved to ${store.kindLabel(kind)}`);
    }),
  );
}

export function deleteRecord(id = recordId()) {
  if (!id) return;
  const title = store.byId.get(id)?.title ?? id;
  store.pick(`Delete ${title}? (moved to .tametable/trash)`, [
    { label: 'No, keep it', run: () => {} },
    {
      label: `Yes, delete ${title}`,
      run: () =>
        guard(async () => {
          await api.remove(id);
          if (store.current === id) store.goBack();
          await store.refresh();
          store.notify(`Deleted ${title}`);
        }),
    },
  ]);
}

export function showIssues() {
  const items: PaletteItem[] = store.issues.map((i) => {
    switch (i.type) {
      case 'broken-link':
        return { label: `Broken link [[${i.target}]]`, hint: i.from, run: () => store.open(i.from) };
      case 'frontmatter-error':
        return { label: `Frontmatter: ${i.error}`, hint: i.id, run: () => store.open(i.id) };
      case 'isolated-scene':
        return { label: 'Scene with no edges', hint: i.id, run: () => store.open(i.id) };
      case 'cycle':
        return { label: `Cycle: ${i.ids.join(' → ')}`, hint: 'scenes', run: () => store.open(i.ids[0]) };
      case 'config-error':
        return { label: `config.toml: ${i.error}`, hint: 'the last good config is in use', run: () => {} };
      case 'bad-book-ref':
        return { label: `Unknown book citation [[${i.target}]]`, hint: i.from, run: () => store.open(i.from) };
      case 'duplicate-id':
        return { label: `Duplicate id ${i.id}`, hint: i.paths.join(', '), run: () => {} };
      default:
        return { label: `${i.type}: ${i.path}`, run: () => {} };
    }
  });
  if (!items.length) return store.notify('No issues');
  store.pick(`Issues (${items.length})`, items);
}

/** Switch the server to another vault (recent list, a path, or a new vault), then reload. */
export async function switchVault() {
  const { current, recent } = await api.vaults();
  const open = (path: string, create = false) =>
    guard(async () => {
      await api.openVault(path, create);
      setHashId(null);
      location.reload();
    });
  const items: PaletteItem[] = recent.map((v) => ({
    label: v.name + (v.path === current ? '  (current)' : ''),
    hint: v.valid ? v.path : `${v.path} (missing)`,
    search: v.path,
    run: () => (v.path === current ? undefined : open(v.path)),
  }));
  items.push(
    {
      label: 'Open another folder…',
      hint: 'path to an existing vault',
      run: async () => {
        const path = await store.ask('Vault folder (path)', '~/');
        if (path) await open(path);
      },
    },
    {
      label: 'New vault…',
      hint: 'creates an empty vault in a new or empty folder',
      run: async () => {
        const path = await store.ask('New vault folder (path)', '~/');
        if (path) await open(path, true);
      },
    },
  );
  store.pick('Switch vault', items);
}

/** Search OpenStreetMap for an address or place name and store the chosen hit as the record's `geo`. */
async function locate(useAddress: boolean) {
  const rec = store.currentRecord;
  if (!rec) return store.notify('Open a record first');
  const address = typeof rec.fields.address === 'string' ? rec.fields.address : '';
  if (useAddress && !address) return store.notify('This record has no address field');
  const query = useAddress ? address : await store.ask('Search an address or place (OpenStreetMap)', address || rec.title);
  if (!query) return;
  store.notify('Searching…');
  await guard(async () => {
    const { results } = await api.geocode(query);
    if (!results.length) return store.notify(`No result for "${query}"`);
    const round = (n: number) => Math.round(n * 1e5) / 1e5;
    store.pick(
      `Location for ${rec.title}`,
      results.map((h) => ({
        label: h.label,
        hint: h.kind,
        run: () =>
          guard(async () => {
            await api.setField(rec.id, 'geo', [round(h.lat), round(h.lon)]);
            if (!address) await api.setField(rec.id, 'address', query);
            await store.refresh();
            store.notify(`Location set for ${rec.title}`);
            store.showOnMap(rec.id);
          }),
      })),
    );
  });
}

function currentGeo(): [number, number] | null {
  const g = store.currentRecord?.fields.geo;
  return Array.isArray(g) && g.length >= 2 ? [Number(g[0]), Number(g[1])] : null;
}

/**
 * Spatial moves between the three areas: the tabbed left pane, the editor
 * (top right) and the side panel under it (bottom right).
 */
function windowMove(dir: 'h' | 'j' | 'k' | 'l') {
  const { tab, side } = store.layout;
  const left = isTab(store.focused);
  if (dir === 'h' && !left) store.focus(tab);
  else if (dir === 'l' && left) store.focus('editor');
  else if (dir === 'j' && store.focused === 'editor' && side) store.focus(side);
  else if (dir === 'k' && isSide(store.focused)) store.focus('editor');
}

/** Cycle the left pane's tabs, focusing the new one. */
function cycleTab(step: number) {
  const tabs = store.tabs;
  const i = tabs.findIndex((t) => t.id === store.layout.tab);
  store.focus(tabs[(i + step + tabs.length) % tabs.length].id);
}

const TAB_KEYS: Record<Panel, string> = {
  tree: 't', scenes: 's', graph: 'g', map: 'm', library: 'r', editor: 'e', backlinks: 'b', local: 'l',
};

// ------------------------------------------------------------ scene DAG

/** A `next` value as a list (it may be absent, a single id, or a list of ids / {to, label}). */
function nextList(v: unknown): unknown[] {
  if (v == null) return [];
  return Array.isArray(v) ? v : [v];
}

/** Append `to` to the `next` of scene `from` (rewrites only that frontmatter key). */
async function addNext(from: string, to: string) {
  const { record } = await api.record(from);
  await api.setField(from, 'next', [...nextList(record.fields.next), to]);
  return record;
}

const isScene = (id: string | null | undefined) => {
  const r = id ? store.byId.get(id) : undefined;
  return !!r && r.kind === 'scene' && !r.parent;
};

/** New scene; with `from`, it follows that scene in the DAG (same act, linked by `next`). */
export async function newScene(from?: string | null) {
  const after = from && isScene(from) ? from : null;
  const fromTitle = after ? store.byId.get(after)?.title : null;
  const title = await store.ask(after ? `New scene after ${fromTitle}: title` : 'New scene: title');
  if (!title) return;
  await guard(async () => {
    const { id } = await api.create({ kind: 'scene', title });
    if (after) {
      const prev = await addNext(after, id);
      if (prev.fields.act != null) await api.setField(id, 'act', prev.fields.act);
    }
    await store.refresh();
    store.open(id);
    store.notify(after ? `${title} follows ${fromTitle}` : `Created ${title}`);
  });
}

/** Link scene `from` to another scene, picked in the finder. */
export function connectScene(from = store.current) {
  if (!from || !isScene(from)) return store.notify('Select a scene first');
  const already = new Set(store.graph.edges.filter((e) => e.from === from).map((e) => e.to));
  const fromTitle = store.byId.get(from)?.title;
  store.pick(
    `Link ${fromTitle} → scene`,
    store.records
      .filter((r) => isScene(r.id) && r.id !== from && !already.has(r.id))
      .map((r) => ({
        label: r.title,
        hint: r.id,
        run: () => linkScenes(from, r.id),
      })),
  );
}

/** Index of the entry of `next` (a list) that leads to scene `to`, or -1. */
function nextIndex(next: unknown[], to: string) {
  return next.findIndex((e) => {
    const t = nextTarget(e);
    return !!t && resolve(t, store.byId)?.id === to;
  });
}

const sceneTitle = (id: string) => store.byId.get(id)?.title ?? id;

/** Remove the `next` link from scene `from` to scene `to` (with its label, if any). */
export function unlinkScenes(from: string, to: string) {
  return guard(async () => {
    const { record } = await api.record(from);
    const next = nextList(record.fields.next);
    const i = nextIndex(next, to);
    if (i < 0) return store.notify(`${sceneTitle(from)} does not lead to ${sceneTitle(to)}`);
    await api.setField(from, 'next', next.filter((_, j) => j !== i));
    await store.refresh();
    store.notify(`Removed ${sceneTitle(from)} → ${sceneTitle(to)}`);
  });
}

/** Set (or, empty, clear) the condition of the `next` link `from` → `to`: `{to, if: "…"}`. */
export async function setCondition(from: string, to: string) {
  const current = store.graph.edges.find((e) => e.from === from && e.to === to)?.condition ?? '';
  const text = await store.ask(`Condition: ${sceneTitle(from)} → ${sceneTitle(to)} (empty: always)`, current);
  if (text === null) return;
  await guard(async () => {
    const { record } = await api.record(from);
    const next = nextList(record.fields.next);
    const i = nextIndex(next, to);
    if (i < 0) return store.notify(`${sceneTitle(from)} does not lead to ${sceneTitle(to)}`);
    const e = next[i];
    const obj: Record<string, unknown> = e && typeof e === 'object' && !Array.isArray(e) ? { ...(e as Record<string, unknown>) } : { to: e };
    const { if: _old, ...rest } = obj;
    const t = text.trim();
    const out = t ? { ...rest, if: t } : rest;
    next[i] = Object.keys(out).length === 1 ? out.to : out; // a bare ref again when nothing else is left
    await api.setField(from, 'next', next);
    await store.refresh();
    store.notify(`${sceneTitle(from)} → ${sceneTitle(to)}: ${t ? `if ${t}` : 'always'}`);
  });
}

/**
 * Insert a new scene on the link `from` → `to`: `from` now leads to the new
 * scene (its entry keeps its place and label), which leads to `to`, in `from`'s act.
 */
export async function insertScene(from: string, to: string) {
  const title = await store.ask(`New scene between ${sceneTitle(from)} and ${sceneTitle(to)}: title`);
  if (!title) return;
  await guard(async () => {
    const { record } = await api.record(from);
    const next = nextList(record.fields.next);
    const i = nextIndex(next, to);
    if (i < 0) return store.notify(`${sceneTitle(from)} does not lead to ${sceneTitle(to)}`);
    // the new scene is complete before `from` points to it
    const { id } = await api.create({ kind: 'scene', title });
    await api.setField(id, 'next', [to]);
    if (record.fields.act != null) await api.setField(id, 'act', record.fields.act);
    const e = next[i];
    next[i] = e && typeof e === 'object' && !Array.isArray(e) ? { ...e, to: id } : id;
    await api.setField(from, 'next', next);
    await store.refresh();
    store.open(id);
    store.notify(`${sceneTitle(from)} → ${title} → ${sceneTitle(to)}`);
  });
}

/** Add `next: to` on scene `from` (the scene graph's drag-to-link, and `c`). */
export function linkScenes(from: string, to: string) {
  if (!isScene(from) || !isScene(to) || from === to) return;
  const title = (id: string) => store.byId.get(id)?.title ?? id;
  if (store.graph.edges.some((e) => e.from === from && e.to === to)) {
    return store.notify(`${title(from)} → ${title(to)} already exists`);
  }
  return guard(async () => {
    await addNext(from, to);
    await store.refresh();
    store.notify(`${title(from)} → ${title(to)}`);
  });
}

// ------------------------------------------------------------ M-x

/** Every leader command in the finder, with its keys (Doom's M-x / SPC :). */
export function commandPalette() {
  const byLabel = new Map<string, { keys: string[]; run: Command['run'] }>();
  for (const c of commands()) {
    if (c.keys === ':') continue;
    const e = byLabel.get(c.label);
    if (e) e.keys.push(c.keys);
    else byLabel.set(c.label, { keys: [c.keys], run: c.run });
  }
  store.pick(
    'M-x',
    [...byLabel].map(([label, { keys, run }]) => ({
      label,
      hint: keys.map((k) => `SPC ${k}`).join(', '),
      search: keys.join(' '),
      run,
    })),
  );
}

export function commands(): Command[] {
  const cmds: Command[] = [
    { keys: 'SPC', label: 'Find record', run: () => findRecord() },
    { keys: '.', label: 'Find record', run: () => findRecord() },
    { keys: ',', label: 'Recent records', run: recentRecords },
    { keys: 'f r', label: 'Recent records', run: recentRecords },
    { keys: 'f f', label: 'Find record', run: () => findRecord() },
    { keys: ':', label: 'Run a command (M-x)', run: commandPalette },
    { keys: 'v v', label: 'Switch vault', run: switchVault },
    { keys: 'h', label: 'Campaign home', run: () => store.open('campaign') },
    { keys: 'n n', label: 'New record', run: () => newRecord() },
    { keys: 'n j', label: 'Open the journal (today\'s entry)', run: openJournal },
    { keys: 'n c', label: 'New sub-note of this record', run: newChild },
    { keys: 'n s', label: 'New scene after this one', run: () => newScene(store.current) },
    { keys: 'r l', label: 'Link this scene to a next scene', run: () => connectScene() },
    { keys: 'r r', label: 'Rename record', run: () => renameRecord() },
    { keys: 'r m', label: 'Move record to kind', run: () => moveRecord() },
    { keys: 'r d', label: 'Delete record', run: () => deleteRecord() },
    { keys: 'c i', label: 'Vault issues', run: showIssues },
    { keys: 's i', label: 'Jump to heading', run: outline.onEditor(outline.jumpToHeading, false) },
    // org-style outline editing; the label carries the editor key (normal and insert mode)
    { keys: 'e c', label: 'Cycle visibility: overview, contents, all (S-TAB)', run: outline.onEditor(outline.cycleGlobal) },
    { keys: 'e a', label: 'Show all (zR)', run: outline.onEditor(outline.openAll) },
    { keys: 'e h', label: 'Promote heading / outdent item (M-h)', run: outline.onEditor(outline.promote) },
    { keys: 'e l', label: 'Demote heading / indent item (M-l)', run: outline.onEditor(outline.demote) },
    { keys: 'e H', label: 'Promote subtree (M-H)', run: outline.onEditor(outline.promoteTree) },
    { keys: 'e L', label: 'Demote subtree (M-L)', run: outline.onEditor(outline.demoteTree) },
    { keys: 'e k', label: 'Move subtree or item up (M-k)', run: outline.onEditor(outline.moveUp) },
    { keys: 'e j', label: 'Move subtree or item down (M-j)', run: outline.onEditor(outline.moveDown) },
    { keys: 'e n', label: 'New heading or item below (C-RET)', run: outline.onEditor(outline.insertBelow) },
    { keys: 'e N', label: 'New heading or item above (C-S-RET)', run: outline.onEditor(outline.insertAbove) },
    { keys: 'e x', label: 'Toggle checkbox (RET on a task)', run: outline.onEditor(outline.addOrToggleCheckbox) },
    { keys: 'e -', label: 'Cycle list bullet', run: outline.onEditor(outline.cycleBullet) },
    { keys: 'e *', label: 'Toggle heading', run: outline.onEditor(outline.toggleHeading) },
    { keys: 'w h', label: 'Focus left pane', run: () => windowMove('h') },
    { keys: 'w l', label: 'Focus editor', run: () => windowMove('l') },
    { keys: 'w j', label: 'Focus panel under the editor', run: () => windowMove('j') },
    { keys: 'w k', label: 'Focus editor', run: () => windowMove('k') },
    { keys: '[', label: 'Previous tab', run: () => cycleTab(-1) },
    { keys: ']', label: 'Next tab', run: () => cycleTab(1) },
    { keys: 't t', label: 'Toggle left pane', run: () => store.toggleLeft() },
    { keys: 't b', label: 'Toggle backlinks panel', run: () => store.toggleSide('backlinks') },
    { keys: 't l', label: 'Toggle local graph panel', run: () => store.toggleSide('local') },
    { keys: 'o e', label: 'Editor', run: () => store.focus('editor') },
    ...[...store.tabs, ...SIDES].map((p) => ({ keys: `o ${TAB_KEYS[p.id]}`, label: p.label, run: () => store.focus(p.id) })),
    { keys: 's s', label: 'Search the records (full text)', run: () => searchRecords() },
    { keys: 's r', label: 'Search the library (rules, lore)', run: () => searchLibrary() },
    { keys: 'f b', label: 'Open a book section', run: () => findSection() },
    { keys: 'l n', label: 'Next section of the book', run: () => stepSection(1) },
    { keys: 'l p', label: 'Previous section of the book', run: () => stepSection(-1) },
    { keys: 'l s', label: 'Search this book (or all)', run: () => searchLibrary(bookPosition()?.book) },
    { keys: 'l f', label: 'Sections of this book', run: () => findSection(bookPosition()?.book) },
    {
      keys: 'l y',
      label: 'Copy a citation of this page',
      run: () => {
        const p = bookPosition();
        if (p) void copyCitation(p.book, p.loc);
        else store.notify('Open a book section first');
      },
    },
    {
      keys: 'l o',
      label: 'Open this page in the PDF viewer',
      run: () => {
        const p = bookPosition();
        if (p) void openExternal(p.book, p.loc);
        else store.notify('Open a book section first');
      },
    },
    { keys: 'o c', label: 'Chat with Claude about this record', run: () => chat(false) },
    { keys: 'o C', label: 'Continue the last chat', run: () => chat(true) },
    {
      keys: 'm p',
      label: 'Place pin: click on the map',
      run: () => {
        if (!store.currentRecord) return store.notify('Open a record first');
        store.pickingPin = true;
        store.focus('map');
        store.notify('Click on the map to place the pin (Esc cancels)');
      },
    },
    { keys: 'm a', label: 'Search an address and set the location', run: () => locate(false) },
    { keys: 'm g', label: 'Locate from this record\'s address field', run: () => locate(true) },
    {
      keys: 'm m',
      label: 'Show this record on the map',
      run: () => {
        const id = recordId();
        if (id) store.showOnMap(id);
      },
    },
    {
      keys: 'm s',
      label: 'Open StreetView here',
      run: () => {
        const g = currentGeo();
        if (!g) return store.notify('This record has no geo');
        window.open(streetViewUrl(g[0], g[1]), '_blank', 'noopener');
      },
    },
  ];
  for (const k of store.config?.kind ?? []) {
    const key = KIND_KEYS[k.name];
    if (key) cmds.push({ keys: `f ${key}`, label: `Find ${k.label.toLowerCase()}`, run: () => findRecord(k.name) });
  }
  return cmds;
}

export const PREFIXES: Record<string, string> = {
  f: 'find', n: 'new', r: 'record', c: 'check', s: 'search', l: 'library', e: 'outline', w: 'window', t: 'toggle', o: 'open', m: 'map', v: 'vault',
};

/** Continuations of a pending leader sequence, for the which-key popup. */
export function continuations(seq: string[]): { key: string; label: string }[] {
  const out = new Map<string, string>();
  for (const c of commands()) {
    const ks = c.keys.split(' ');
    if (ks.length <= seq.length || !seq.every((k, i) => ks[i] === k)) continue;
    const next = ks[seq.length];
    out.set(next, ks.length === seq.length + 1 ? c.label : `+${PREFIXES[next] ?? '…'}`);
  }
  return [...out].map(([key, label]) => ({ key, label }));
}

function keyName(e: KeyboardEvent): string | null {
  if (e.key === ' ') return 'SPC';
  if (e.key.length === 1) return e.key;
  return null;
}

/** Feed one key to the pending leader sequence. */
function leaderKey(e: KeyboardEvent) {
  e.preventDefault();
  e.stopPropagation();
  if (e.key === 'Escape') return void (store.leader = null);
  const k = keyName(e);
  if (!k) return; // modifiers etc.
  const seq = [...store.leader!, k];
  const exact = commands().find((c) => c.keys === seq.join(' '));
  if (exact) {
    store.leader = null;
    void exact.run();
  } else if (continuations(seq).length) {
    store.leader = seq;
  } else {
    store.leader = null;
  }
}

export function startLeader() {
  store.leader = [];
}

function inTextInput(t: EventTarget | null) {
  const el = t as HTMLElement | null;
  return !!el && (el.tagName === 'INPUT' || el.tagName === 'TEXTAREA' || el.isContentEditable);
}

/** Global key handling: leader sequences outside the editor, Esc. */
export function installKeys() {
  window.addEventListener(
    'keydown',
    (e) => {
      if (store.palette) return;
      if (store.leader) return leaderKey(e);
      if (e.key === 'Escape' && store.pickingPin) {
        store.pickingPin = false;
        return;
      }
      if (e.key === ' ' && !inTextInput(e.target) && !e.ctrlKey && !e.metaKey) {
        e.preventDefault();
        startLeader();
      }
      if (e.altKey && e.code === 'KeyX') {
        // M-x, like Emacs: the command palette, from anywhere (the editor included)
        e.preventDefault();
        e.stopPropagation();
        return commandPalette();
      }
      if (e.ctrlKey && e.key === 'o' && !inTextInput(e.target)) {
        e.preventDefault();
        store.goBack();
      }
      if (e.ctrlKey && e.key === 'i' && !inTextInput(e.target)) {
        e.preventDefault();
        store.goForward();
      }
    },
    true,
  );
}

/** Open Claude Code in a terminal on the vault (read-only, with the
 *  tametable MCP tools), about the current record, with an optional first
 *  question; or continue the last chat. */
async function chat(resume: boolean) {
  const id = store.currentRecord?.id;
  const question = await store.ask(resume ? 'Continue the chat (optional message)' : 'Ask Claude (optional)');
  if (question === null) return;
  try {
    const r = await api.chat({ id, question: question || undefined, continue: resume });
    store.notify(`Chat opened in ${r.terminal.split('/').pop()}`);
  } catch (e) {
    store.notify(`Chat: ${(e as Error).message}`);
  }
}

/** Full-text search over the records (`SPC s s`): titles, aliases, tags and bodies. */
export function searchRecords(initial = '') {
  store.search(
    'Search records',
    async (q) =>
      (await api.searchRecords(q))
        .map((h): PaletteItem | null => {
          const r = store.byId.get(h.id);
          if (!r) return null;
          return {
            label: r.title,
            hint: r.parent ? `${store.kindLabel(r.kind)} › ${store.byId.get(r.parent)?.title ?? r.parent}` : store.kindLabel(r.kind),
            detailHtml: h.snippet ? markRanges(h.snippet, h.highlights) : undefined,
            run: () => store.open(r.id),
          };
        })
        .filter((i): i is PaletteItem => !!i),
    initial,
  );
}

const JOURNAL = 'journal';

/**
 * The global journal (`SPC n j`): one note, `notes/journal.md`, created on
 * first use. Opening it adds a `## YYYY-MM-DD` heading for today if the last
 * one is older, and puts the cursor at the end, ready to write.
 */
export function openJournal() {
  return guard(async () => {
    if (!store.byId.has(JOURNAL)) {
      await api.create({ kind: 'note', title: 'Journal' });
      await store.refresh();
    }
    const d = new Date();
    const pad = (n: number) => String(n).padStart(2, '0');
    const heading = `## ${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
    const { record, text } = await api.record(JOURNAL);
    if (!text.split('\n').some((l) => l.trim() === heading)) {
      await api.save(JOURNAL, `${text.replace(/\s*$/, '')}\n\n${heading}\n\n`, record.hash);
    }
    store.open(JOURNAL);
    store.focus('editor');
    // The editor loads the record asynchronously: wait for it, then go to the end.
    setTimeout(
      outline.onEditor((v) => {
        v.dispatch({ selection: { anchor: v.state.doc.length }, scrollIntoView: true });
      }),
      250,
    );
  });
}
