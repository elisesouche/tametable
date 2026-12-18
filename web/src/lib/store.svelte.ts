import { api, ApiError } from './api';
import { bookDocId, parseBookDocId } from './bookdoc';
import type {
  Book,
  BookDoc,
  BookSection,
  Config,
  FullRecord,
  Issue,
  LibraryInfo,
  LinkEdge,
  PlaceFeature,
  SceneGraph,
  Summary,
} from './types';

/** Tabs of the left pane. */
export type Tab = 'tree' | 'scenes' | 'graph' | 'map' | 'library';
/** Views of the panel under the editor. */
export type Side = 'backlinks' | 'local';
export type Panel = Tab | Side | 'editor';

export const TABS: { id: Tab; label: string }[] = [
  { id: 'tree', label: 'Records' },
  { id: 'scenes', label: 'Scenes' },
  { id: 'graph', label: 'Graph' },
  { id: 'map', label: 'Map' },
  { id: 'library', label: 'Library' },
];
export const SIDES: { id: Side; label: string }[] = [
  { id: 'backlinks', label: 'Backlinks' },
  { id: 'local', label: 'Local graph' },
];
export const isTab = (p: Panel): p is Tab => TABS.some((t) => t.id === p);
export const isSide = (p: Panel): p is Side => SIDES.some((s) => s.id === p);

/** What the layout remembers between visits (localStorage). */
interface Layout {
  tab: Tab;
  side: Side | null;
  left: boolean;
  /** Width of the left pane and height of the editor, as fractions. */
  splitX: number;
  splitY: number;
}
const LAYOUT_KEY = 'tametable.layout';
const DEFAULT_LAYOUT: Layout = { tab: 'tree', side: 'backlinks', left: true, splitX: 0.6, splitY: 0.63 };

function loadLayout(): Layout {
  try {
    return { ...DEFAULT_LAYOUT, ...JSON.parse(localStorage.getItem(LAYOUT_KEY) ?? '{}') };
  } catch {
    return DEFAULT_LAYOUT;
  }
}

export interface PaletteItem {
  label: string;
  hint?: string;
  /** A second line (a search snippet), as safe HTML. */
  detailHtml?: string;
  /** Extra text matched by the fuzzy finder (aliases, id…). */
  search?: string;
  run: () => void | Promise<void>;
}

export type PaletteRequest =
  | { mode: 'pick'; prompt: string; items: PaletteItem[] }
  /** Items come from the server for each query, ranked there (no fuzzy filtering). */
  | { mode: 'search'; prompt: string; initial: string; search: (query: string) => Promise<PaletteItem[]> }
  | {
      mode: 'text';
      prompt: string;
      initial: string;
      submit: (text: string) => void | Promise<void>;
      cancel: () => void;
    };

type ChangeListener = (changed: string[], deleted: string[]) => void;

/** What the server pushes on the WebSocket. */
type ServerMessage =
  | { type: 'changed'; changed: string[]; deleted: string[]; renamed?: Record<string, string> }
  | { type: 'vault' }
  | { type: 'focus'; id: string };

/** The record id in the URL hash (`#police/audition`), or ''. */
const hashId = () => decodeURIComponent(location.hash.slice(1));

/** Show `id` in the URL hash without a history entry; `null` clears the hash. */
export function setHashId(id: string | null) {
  history.replaceState(null, '', id === null ? location.pathname : '#' + encodeURIComponent(id));
}

class Store {
  config = $state<Config | null>(null);
  records = $state<Summary[]>([]);
  byId = $derived(new Map(this.records.map((r) => [r.id, r])));
  graph = $state<SceneGraph>({ nodes: [], edges: [] });
  /** Every resolved link between records (body links and refs). */
  links = $state<LinkEdge[]>([]);
  places = $state<PlaceFeature[]>([]);
  issues = $state<Issue[]>([]);
  /** The game's books, when the vault's config names a library. */
  library = $state<LibraryInfo | null>(null);
  books = $derived(new Map<string, Book>((this.library?.books ?? []).map((b) => [b.id, b])));
  /** Every section of every book, in reading order: each opens like a record, as `book:<book>/<slug>`. */
  bookDocs = $state<BookSection[]>([]);
  bookSections = $derived(new Map<string, BookSection>(this.bookDocs.map((s) => [bookDocId(s.book, s.slug), s])));
  /** The section open in the editor (set by the editor once loaded), null when a record is open. */
  bookDoc = $state<BookDoc | null>(null);
  /** The page under the editor's cursor in `bookDoc`. */
  bookPage = $state<string | null>(null);
  /** Asks the editor to put the cursor on a page of a section; `n` re-triggers the same place. */
  bookGoto = $state<{ id: string; loc: string | null; n: number } | null>(null);
  /** Sections fetched by `openBook`, for the editor to use at once (cleared when the library changes). */
  bookCache = new Map<string, BookDoc>();

  current = $state<string | null>(null);
  /** Parsed record of `current`, set by the editor once loaded or saved. */
  currentRecord = $state<FullRecord | null>(null);
  back: string[] = [];
  forward: string[] = [];
  /** Records opened, most recent first (`SPC ,`), remembered per vault. */
  recent: string[] = [];
  private recentKey = '';

  focused = $state<Panel>('editor');
  /** Left pane: everything but the editor, as tabs. Right: the editor over a toggleable panel. */
  layout = $state<Layout>(loadLayout());
  /** The server has no vault yet (first run): only `SPC v v` is useful. */
  noVault = $state(false);
  focusers: Partial<Record<Panel, () => void>> = {};

  palette = $state<PaletteRequest | null>(null);
  leader = $state<string[] | null>(null);
  toast = $state<string | null>(null);
  pickingPin = $state(false);

  private listeners = new Set<ChangeListener>();
  private ws: WebSocket | null = null;
  private toastTimer: ReturnType<typeof setTimeout> | undefined;

  private refreshSeq = 0;
  private latestRefresh: Promise<void> = Promise.resolve();

  /**
   * Reload everything derived from the vault. Calls may overlap (a rename
   * sends two change messages): a call overtaken by a newer one drops its
   * now stale answers and resolves when the newer one has landed.
   */
  refresh(): Promise<void> {
    const seq = ++this.refreshSeq;
    this.latestRefresh = this.fetchAll(seq);
    return this.latestRefresh;
  }

  private async fetchAll(seq: number): Promise<void> {
    const [records, graph, links, places, issues] = await Promise.all([
      api.records(),
      api.scenes(),
      api.links(),
      api.places(),
      api.issues(),
    ]);
    if (seq !== this.refreshSeq) return this.latestRefresh;
    this.records = records;
    this.graph = graph;
    this.links = links.edges;
    this.places = places.features;
    this.issues = issues;
  }

  async init() {
    const { current } = await api.vaults();
    if (!current) {
      this.noVault = true;
      return;
    }
    this.recentKey = `tametable.recent:${current}`;
    try {
      this.recent = JSON.parse(localStorage.getItem(this.recentKey) ?? '[]');
    } catch {
      this.recent = [];
    }
    this.config = await api.config();
    await Promise.all([this.refresh(), this.loadLibrary()]);
    this.connect();
    const fromHash = hashId();
    const start = this.byId.has(fromHash) || this.isBookDoc(fromHash) ? fromHash : this.byId.has('campaign') ? 'campaign' : this.records[0]?.id;
    if (start) this.open(start, false);
    window.addEventListener('hashchange', () => {
      const id = hashId();
      if (id && id !== this.current && (this.byId.has(id) || this.isBookDoc(id))) this.open(id);
    });
  }

  open(id: string, push = true) {
    if (id === this.current) return;
    if (push && this.current) {
      this.back.push(this.current);
      this.forward = [];
    }
    this.current = id;
    setHashId(id);
    this.send({ type: 'focus', id });
    this.setRecent([id, ...this.recent.filter((r) => r !== id)]);
  }

  private setRecent(ids: string[]) {
    this.recent = [...new Set(ids)].slice(0, 100);
    if (this.recentKey) localStorage.setItem(this.recentKey, JSON.stringify(this.recent));
  }

  goBack() {
    const id = this.back.pop();
    if (!id) return;
    if (this.current) this.forward.push(this.current);
    this.open(id, false);
  }

  goForward() {
    const id = this.forward.pop();
    if (!id) return;
    if (this.current) this.back.push(this.current);
    this.open(id, false);
  }

  /** Show a panel (switching tab, opening the left pane or the side panel) and focus it. */
  focus(p: Panel) {
    if (isTab(p)) {
      this.layout.tab = p;
      this.layout.left = true;
    } else if (isSide(p)) {
      this.layout.side = p;
    }
    this.focused = p;
    queueMicrotask(() => this.focusers[p]?.());
  }

  /** Show `s` under the editor, or hide the panel if it already shows `s`. */
  toggleSide(s: Side) {
    if (this.layout.side === s) {
      this.layout.side = null;
      if (this.focused === s) this.focus('editor');
    } else {
      this.layout.side = s;
    }
  }

  /** Asks the map to show a record's location; `n` re-triggers the same id. */
  mapFocus = $state<{ id: string; n: number } | null>(null);

  /** Switch the left pane to the map (without taking keyboard focus) and fly to `id`. */
  showOnMap(id: string) {
    this.layout.left = true;
    this.layout.tab = 'map';
    this.mapFocus = { id, n: (this.mapFocus?.n ?? 0) + 1 };
  }

  /** The left pane's tabs; Library only when the vault has one. */
  get tabs() {
    return TABS.filter((t) => t.id !== 'library' || this.library);
  }

  async loadLibrary() {
    try {
      const { library, error } = await api.library();
      this.library = library;
      this.bookCache.clear();
      this.bookDocs = library ? await api.bookDocs().catch(() => []) : [];
      if (!library && this.layout.tab === 'library') this.layout.tab = 'tree';
      if (error) this.notify(`Library: ${error}`);
    } catch {
      this.library = null;
      this.bookDocs = [];
    }
  }

  /** Whether `id` names a section of a known book (`book:<book>/<slug>`) rather than a record. */
  isBookDoc(id: string): boolean {
    const p = parseBookDocId(id);
    return !!p && this.books.has(p.book);
  }

  /** A title and a hint for any id the editor can show: a record or a section of a book. */
  describe(id: string): { title: string; hint: string } | null {
    const r = this.byId.get(id);
    if (r) return { title: r.title, hint: this.kindLabel(r.kind) };
    const s = this.bookSections.get(id);
    if (!s) return null;
    const book = this.books.get(s.book)?.title ?? s.book;
    return { title: s.title, hint: [book, ...s.path].join(' › ') };
  }

  /** Open a book in the editor, at the section holding `loc` (a page, or a text source's anchor), else its first. */
  async openBook(book: string, loc: string | null = null) {
    if (!this.books.has(book)) return this.notify(`No book "${book}" in the library`);
    try {
      const doc = await api.bookDoc({ book, loc });
      const id = bookDocId(book, doc.section.slug);
      this.bookCache.set(id, doc);
      this.bookGoto = { id, loc, n: (this.bookGoto?.n ?? 0) + 1 };
      this.open(id);
      this.focus('editor');
    } catch (e) {
      this.notify(e instanceof ApiError ? e.message : String(e));
    }
  }

  /** Open one section of a book in the editor. */
  openSection(book: string, slug: string, loc: string | null = null) {
    const id = bookDocId(book, slug);
    this.bookGoto = { id, loc, n: (this.bookGoto?.n ?? 0) + 1 };
    this.open(id);
    this.focus('editor');
  }

  toggleLeft() {
    this.layout.left = !this.layout.left;
    if (!this.layout.left && isTab(this.focused)) this.focus('editor');
  }

  saveLayout() {
    localStorage.setItem(LAYOUT_KEY, JSON.stringify(this.layout));
  }

  notify(msg: string) {
    this.toast = msg;
    clearTimeout(this.toastTimer);
    this.toastTimer = setTimeout(() => (this.toast = null), 3500);
  }

  onChange(fn: ChangeListener) {
    this.listeners.add(fn);
    return () => this.listeners.delete(fn);
  }

  private send(msg: unknown) {
    if (this.ws?.readyState === WebSocket.OPEN) this.ws.send(JSON.stringify(msg));
  }

  private connect() {
    const proto = location.protocol === 'https:' ? 'wss' : 'ws';
    const ws = new WebSocket(`${proto}://${location.host}/ws`);
    this.ws = ws;
    ws.onmessage = (ev) => {
      this.receive(JSON.parse(ev.data) as ServerMessage).catch((e) =>
        this.notify(`Cannot refresh from the server: ${(e as Error).message}`),
      );
    };
    ws.onclose = () => setTimeout(() => this.connect(), 1000);
  }

  private async receive(msg: ServerMessage) {
    switch (msg.type) {
      case 'changed': {
        await this.refresh();
        if (msg.renamed) this.setRecent(this.recent.map((id) => msg.renamed![id] ?? id));
        // the record shown was renamed (here or in another tab): follow it
        const renamedTo = this.current ? msg.renamed?.[this.current] : undefined;
        if (renamedTo && this.byId.has(renamedTo)) {
          this.current = renamedTo;
          setHashId(renamedTo);
        }
        for (const fn of this.listeners) fn(msg.changed, msg.deleted);
        if (this.current && msg.deleted.includes(this.current) && !this.byId.has(this.current)) {
          this.notify(`${this.current} was deleted`);
        }
        break;
      }
      case 'vault':
        // another tab switched vaults: everything we hold is stale
        setHashId(null);
        location.reload();
        break;
      case 'focus':
        // from other clients (e.g. Emacs): to be followed later
        break;
    }
  }

  // ------------------------------------------------------------ palette

  pick(prompt: string, items: PaletteItem[]) {
    this.palette = { mode: 'pick', prompt, items };
  }

  search(prompt: string, search: (query: string) => Promise<PaletteItem[]>, initial = '') {
    this.palette = { mode: 'search', prompt, initial, search };
  }

  ask(prompt: string, initial = ''): Promise<string | null> {
    return new Promise((resolve) => {
      this.palette = { mode: 'text', prompt, initial, submit: (t) => resolve(t), cancel: () => resolve(null) };
    });
  }

  kindLabel(kind: string) {
    return this.config?.kind.find((k) => k.name === kind)?.label ?? kind;
  }
}

export const store = new Store();
