// Commands and their Doom-style leader bindings (SPC …).
import { api, ApiError } from './api';
import { streetViewUrl } from './links';
import { store, type Panel, type PaletteItem } from './store.svelte';

export interface Command {
  keys: string; // e.g. "f f", after SPC
  label: string;
  run: () => void | Promise<void>;
}

const KIND_KEYS: Record<string, string> = {
  scene: 's', place: 'p', character: 'c', pc: 'j', faction: 'a',
  item: 'i', session: 'e', note: 'n', handout: 'h',
};

function recordItems(kind?: string): PaletteItem[] {
  return store.records
    .filter((r) => !kind || r.kind === kind)
    .map((r) => ({
      label: r.title,
      hint: r.parent ? `${store.kindLabel(r.kind)} › ${store.byId.get(r.parent)?.title ?? r.parent}` : store.kindLabel(r.kind),
      search: [r.id, ...r.aliases].join(' '),
      run: () => store.open(r.id),
    }));
}

export function findRecord(kind?: string) {
  store.pick(kind ? `Find ${store.kindLabel(kind).toLowerCase()}` : 'Find record', recordItems(kind));
}

async function guard(f: () => Promise<void>) {
  try {
    await f();
  } catch (e) {
    store.notify(e instanceof ApiError ? e.message : String(e));
  }
}

export function newRecord(kind?: string) {
  const create = async (k: string) => {
    const title = await store.ask(`New ${store.kindLabel(k).toLowerCase()}: title`);
    if (!title) return;
    await guard(async () => {
      const { id } = await api.create({ kind: k, title });
      await store.refresh();
      store.open(id);
      store.focus('editor');
    });
  };
  if (kind) return create(kind);
  store.pick(
    'New record: kind',
    (store.config?.kind ?? []).map((k) => ({ label: k.label, hint: k.name, run: () => create(k.name) })),
  );
}

export async function newChild() {
  const parent = store.current;
  if (!parent) return;
  const title = await store.ask(`New sub-note of ${store.byId.get(parent)?.title}: title`);
  if (!title) return;
  await guard(async () => {
    const { id } = await api.create({ parent, title });
    await store.refresh();
    store.open(id);
    store.focus('editor');
  });
}

export async function renameRecord(id = store.current) {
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

export function moveRecord(id = store.current) {
  if (!id || id === 'campaign' || store.byId.get(id)?.parent) return;
  store.pick(
    `Move ${store.byId.get(id)?.title} to kind`,
    (store.config?.kind ?? []).map((k) => ({
      label: k.label,
      hint: k.name,
      run: () =>
        guard(async () => {
          await api.move(id, k.name);
          await store.refresh();
          store.notify(`Moved to ${k.label}`);
        }),
    })),
  );
}

export function deleteRecord(id = store.current) {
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
      case 'duplicate-id':
        return { label: `Duplicate id ${i.id}`, hint: i.paths.join(', '), run: () => {} };
      default:
        return { label: `${i.type}: ${i.path}`, run: () => {} };
    }
  });
  if (!items.length) return store.notify('No issues');
  store.pick(`Issues (${items.length})`, items);
}

function currentGeo(): [number, number] | null {
  const g = store.currentRecord?.fields.geo;
  return Array.isArray(g) && g.length >= 2 ? [Number(g[0]), Number(g[1])] : null;
}

const WINDOW_MOVES: Record<Panel, Partial<Record<'h' | 'j' | 'k' | 'l', Panel>>> = {
  tree: { l: 'editor' },
  editor: { h: 'tree', l: 'graph', j: 'info' },
  info: { h: 'tree', k: 'editor', l: 'map' },
  graph: { h: 'editor', j: 'map' },
  map: { h: 'info', k: 'graph' },
};

function windowMove(dir: 'h' | 'j' | 'k' | 'l') {
  let p: Panel | undefined = WINDOW_MOVES[store.focused][dir];
  // skip hidden panels
  while (p && !store.shown[p]) p = WINDOW_MOVES[p][dir];
  if (p) store.focus(p);
}

export function commands(): Command[] {
  const cmds: Command[] = [
    { keys: 'SPC', label: 'Find record', run: () => findRecord() },
    { keys: '.', label: 'Find record', run: () => findRecord() },
    { keys: 'f f', label: 'Find record', run: () => findRecord() },
    { keys: 'h', label: 'Campaign home', run: () => store.open('campaign') },
    { keys: 'n n', label: 'New record', run: () => newRecord() },
    { keys: 'n c', label: 'New sub-note of this record', run: newChild },
    { keys: 'r r', label: 'Rename record', run: () => renameRecord() },
    { keys: 'r m', label: 'Move record to kind', run: () => moveRecord() },
    { keys: 'r d', label: 'Delete record', run: () => deleteRecord() },
    { keys: 'c i', label: 'Vault issues', run: showIssues },
    { keys: 'w h', label: 'Window left', run: () => windowMove('h') },
    { keys: 'w j', label: 'Window down', run: () => windowMove('j') },
    { keys: 'w k', label: 'Window up', run: () => windowMove('k') },
    { keys: 'w l', label: 'Window right', run: () => windowMove('l') },
    { keys: 't t', label: 'Toggle record tree', run: () => (store.shown.tree = !store.shown.tree) },
    { keys: 't i', label: 'Toggle info panel', run: () => (store.shown.info = !store.shown.info) },
    { keys: 't g', label: 'Toggle scene graph', run: () => (store.shown.graph = !store.shown.graph) },
    { keys: 't m', label: 'Toggle map', run: () => (store.shown.map = !store.shown.map) },
    { keys: 'o g', label: 'Focus scene graph', run: () => store.focus('graph') },
    { keys: 'o m', label: 'Focus map', run: () => store.focus('map') },
    { keys: 'o t', label: 'Focus record tree', run: () => store.focus('tree') },
    {
      keys: 'm p',
      label: 'Place pin: click on the map',
      run: () => {
        if (store.currentRecord?.kind !== 'place') return store.notify('Open a place first');
        store.pickingPin = true;
        store.focus('map');
        store.notify('Click on the map to place the pin (Esc cancels)');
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
  f: 'find', n: 'new', r: 'record', c: 'check', w: 'window', t: 'toggle', o: 'open', m: 'map',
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
