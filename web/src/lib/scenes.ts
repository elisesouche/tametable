// Editing the scene DAG: the `next` refs between top-level scenes. Shared by
// the leader keys and the scene graph (drag to link, click an edge).
import { api } from './api';
import { nextTarget, resolve } from './links';
import { guard } from './records';
import { store } from './store.svelte';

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

const sceneTitle = (id: string) => store.byId.get(id)?.title ?? id;

/** Index of the entry of `next` (a list) that leads to scene `to`, or -1. */
function nextIndex(next: unknown[], to: string) {
  return next.findIndex((e) => {
    const t = nextTarget(e);
    return !!t && resolve(t, store.byId)?.id === to;
  });
}

/** New scene; with `from`, it follows that scene in the DAG (same act, linked by `next`). */
export async function newScene(from?: string | null) {
  const after = from && isScene(from) ? from : null;
  const fromTitle = after ? sceneTitle(after) : null;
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
  store.pick(
    `Link ${sceneTitle(from)} → scene`,
    store.records
      .filter((r) => isScene(r.id) && r.id !== from && !already.has(r.id))
      .map((r) => ({
        label: r.title,
        hint: r.id,
        run: () => linkScenes(from, r.id),
      })),
  );
}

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
  if (store.graph.edges.some((e) => e.from === from && e.to === to)) {
    return store.notify(`${sceneTitle(from)} → ${sceneTitle(to)} already exists`);
  }
  return guard(async () => {
    await addNext(from, to);
    await store.refresh();
    store.notify(`${sceneTitle(from)} → ${sceneTitle(to)}`);
  });
}
