import { api } from './api';
import type { Config, FullRecord, Issue, PlaceFeature, SceneGraph, Summary } from './types';

export type Panel = 'tree' | 'editor' | 'info' | 'graph' | 'map';

export interface PaletteItem {
  label: string;
  hint?: string;
  detail?: string;
  /** Extra text matched by the fuzzy finder (aliases, id…). */
  search?: string;
  run: () => void | Promise<void>;
}

export type PaletteRequest =
  | { mode: 'pick'; prompt: string; items: PaletteItem[] }
  | {
      mode: 'text';
      prompt: string;
      initial: string;
      submit: (text: string) => void | Promise<void>;
      cancel: () => void;
    };

type ChangeListener = (changed: string[], deleted: string[]) => void;

class Store {
  config = $state<Config | null>(null);
  records = $state<Summary[]>([]);
  byId = $derived(new Map(this.records.map((r) => [r.id, r])));
  graph = $state<SceneGraph>({ nodes: [], edges: [] });
  places = $state<PlaceFeature[]>([]);
  issues = $state<Issue[]>([]);

  current = $state<string | null>(null);
  /** Parsed record of `current`, set by the editor once loaded or saved. */
  currentRecord = $state<FullRecord | null>(null);
  back: string[] = [];
  forward: string[] = [];

  focused = $state<Panel>('editor');
  /** The visible main tab; the tree is a sidebar, the rest are tabs. */
  tab = $state<Exclude<Panel, 'tree'>>('editor');
  shown = $state<Record<Panel, boolean>>({ tree: true, editor: true, info: true, graph: true, map: true });
  focusers: Partial<Record<Panel, () => void>> = {};

  palette = $state<PaletteRequest | null>(null);
  leader = $state<string[] | null>(null);
  toast = $state<string | null>(null);
  pickingPin = $state(false);

  private listeners = new Set<ChangeListener>();
  private ws: WebSocket | null = null;
  private toastTimer: ReturnType<typeof setTimeout> | undefined;

  async refresh() {
    const [records, graph, places, issues] = await Promise.all([
      api.records(),
      api.scenes(),
      api.places(),
      api.issues(),
    ]);
    this.records = records;
    this.graph = graph;
    this.places = places.features;
    this.issues = issues;
  }

  async init() {
    this.config = await api.config();
    await this.refresh();
    this.connect();
    const fromHash = decodeURIComponent(location.hash.slice(1));
    const start = this.byId.has(fromHash) ? fromHash : this.byId.has('campaign') ? 'campaign' : this.records[0]?.id;
    if (start) this.open(start, false);
    window.addEventListener('hashchange', () => {
      const id = decodeURIComponent(location.hash.slice(1));
      if (id && id !== this.current && this.byId.has(id)) this.open(id);
    });
  }

  open(id: string, push = true) {
    if (id === this.current) return;
    if (push && this.current) {
      this.back.push(this.current);
      this.forward = [];
    }
    this.current = id;
    history.replaceState(null, '', '#' + encodeURIComponent(id));
    this.send({ type: 'focus', id });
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

  focus(p: Panel) {
    if (p === 'tree') this.shown.tree = true;
    else this.tab = p;
    this.focused = p;
    queueMicrotask(() => this.focusers[p]?.());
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
    ws.onmessage = async (ev) => {
      const msg = JSON.parse(ev.data);
      if (msg.type === 'changed') {
        await this.refresh();
        for (const fn of this.listeners) fn(msg.changed, msg.deleted);
        if (this.current && msg.deleted.includes(this.current) && !this.byId.has(this.current)) {
          this.notify(`${this.current} was deleted`);
        }
      }
      if (msg.type === 'vault') {
        // another tab switched vaults: everything we hold is stale
        history.replaceState(null, '', location.pathname);
        location.reload();
      }
      // `focus` messages from other clients (e.g. Emacs) are followed later
    };
    ws.onclose = () => setTimeout(() => this.connect(), 1000);
  }

  // ------------------------------------------------------------ palette

  pick(prompt: string, items: PaletteItem[]) {
    this.palette = { mode: 'pick', prompt, items };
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
