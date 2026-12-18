// The command registry and its Doom-style leader bindings (SPC …), which-key,
// M-x, and the global keys. The commands themselves live by topic:
// records.ts, scenes.ts, library.ts, cm/outline.ts; small ones stay here.
import { api } from './api';
import { streetViewUrl } from './links';
import * as outline from './cm/outline';
import { bookPosition, copyCitation, findSection, openExternal, searchLibrary, stepSection } from './library';
import {
  deleteRecord,
  findByTag,
  findRecord,
  guard,
  moveRecord,
  newChild,
  newRecord,
  openJournal,
  recentRecords,
  recordId,
  renameRecord,
  searchRecords,
  showIssues,
} from './records';
import { connectScene, newScene } from './scenes';
import { isSide, isTab, setHashId, SIDES, store, type Panel, type PaletteItem } from './store.svelte';

export interface Command {
  keys: string; // e.g. "f f", after SPC
  label: string;
  run: () => void | Promise<void>;
}

/** `SPC f <key>` finds records of a kind. Keys of the default kinds; other kinds get a free letter. */
const KIND_KEYS: Record<string, string> = {
  scene: 's', place: 'p', character: 'c', pc: 'j', faction: 'a',
  item: 'i', session: 'e', note: 'n', handout: 'h',
};
/** Taken under `SPC f` by other commands. */
const F_TAKEN = ['f', 'r', 'b', 't'];

function kindKeys(): Map<string, string> {
  const kinds = store.config?.kind ?? [];
  const taken = new Set([...F_TAKEN, ...kinds.map((k) => KIND_KEYS[k.name]).filter(Boolean)]);
  const out = new Map<string, string>();
  for (const k of kinds) {
    let key = KIND_KEYS[k.name];
    if (!key) {
      key = [...`${k.name}${k.label}`.toLowerCase()].find((c) => /[a-z]/.test(c) && !taken.has(c)) ?? '';
      if (key) taken.add(key);
    }
    if (key) out.set(k.name, key);
  }
  return out;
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
    { keys: 'f t', label: 'Find record by tag', run: findByTag },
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
  const keys = kindKeys();
  for (const k of store.config?.kind ?? []) {
    const key = keys.get(k.name);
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
  // ESC and C-g quit; DEL goes back up one level (and quits at the top), as in Doom
  if (e.key === 'Escape' || (e.ctrlKey && e.key === 'g')) return void (store.leader = null);
  if (e.key === 'Backspace') return void (store.leader = store.leader!.length ? store.leader!.slice(0, -1) : null);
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

