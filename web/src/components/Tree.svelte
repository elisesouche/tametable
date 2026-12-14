<script lang="ts">
  import { store } from '../lib/store.svelte';
  import { deleteRecord, moveRecord, newRecord, renameRecord } from '../lib/commands';
  import type { Summary } from '../lib/types';

  let el: HTMLDivElement;
  let collapsed = $state<Record<string, boolean>>({});
  let cursor = $state<string | null>(null);

  interface Row { id: string; title: string; depth: number; kind: string }
  interface Group { kind: string; label: string; rows: Row[] }

  const groups = $derived.by((): Group[] => {
    const kids = groupBy(store.records.filter((r) => r.parent), (r) => r.parent!);
    const rowsFor = (r: Summary, depth: number): Row[] => [
      { id: r.id, title: r.title, depth, kind: r.kind },
      ...(kids.get(r.id) ?? []).flatMap((c) => rowsFor(c, depth + 1)),
    ];
    const byTitle = (a: Summary, b: Summary) => a.title.localeCompare(b.title, 'fr');
    const out: Group[] = [];
    const campaign = store.byId.get('campaign');
    if (campaign) out.push({ kind: 'campaign', label: 'Campagne', rows: rowsFor(campaign, 0) });
    for (const k of store.config?.kind ?? []) {
      let top = store.records.filter((r) => r.kind === k.name && !r.parent);
      top = k.name === 'scene' ? sceneOrder(top) : top.sort(byTitle);
      out.push({ kind: k.name, label: k.label, rows: top.flatMap((r) => rowsFor(r, 0)) });
    }
    return out;
  });

  function groupBy<T>(items: T[], key: (t: T) => string): Map<string, T[]> {
    const out = new Map<string, T[]>();
    for (const it of items) {
      const k = key(it);
      const list = out.get(k);
      if (list) list.push(it);
      else out.set(k, [it]);
    }
    return out;
  }

  // scenes follow the graph: act, then the order given by the import / edges
  function sceneOrder(list: Summary[]): Summary[] {
    const pos = new Map(store.graph.nodes.map((n, i) => [n.id, i]));
    const acts = new Map(store.graph.nodes.map((n) => [n.id, Number(n.act ?? 999)]));
    const depth = new Map<string, number>();
    const preds = new Map(
      [...groupBy(store.graph.edges, (e) => e.to)].map(([to, es]) => [to, es.map((e) => e.from)]),
    );
    const d = (id: string, seen = new Set<string>()): number => {
      if (depth.has(id)) return depth.get(id)!;
      if (seen.has(id)) return 0;
      seen.add(id);
      const v = Math.max(-1, ...(preds.get(id) ?? []).map((p) => d(p, seen))) + 1;
      depth.set(id, v);
      return v;
    };
    const act = (id: string) => acts.get(id) ?? 999;
    return [...list].sort((a, b) => act(a.id) - act(b.id) || d(a.id) - d(b.id) || (pos.get(a.id) ?? 0) - (pos.get(b.id) ?? 0));
  }

  const visible = $derived(groups.flatMap((g) => (collapsed[g.kind] ? [] : g.rows)));

  $effect(() => {
    store.focusers.tree = () => {
      cursor ??= store.current;
      el.focus();
    };
  });

  $effect(() => {
    const id = store.current;
    if (id && store.focused !== 'tree') cursor = id;
    queueMicrotask(() => el?.querySelector('.cursor')?.scrollIntoView({ block: 'nearest' }));
  });

  function jump(id: string | undefined) {
    if (id) cursor = id;
    queueMicrotask(() => el.querySelector('.cursor')?.scrollIntoView({ block: 'nearest' }));
  }

  function move(delta: number) {
    const i = visible.findIndex((r) => r.id === cursor);
    jump(visible[Math.max(0, Math.min(visible.length - 1, (i < 0 ? 0 : i) + delta))]?.id);
  }

  function onKey(e: KeyboardEvent) {
    if (e.ctrlKey || e.metaKey || e.altKey) return;
    const row = visible.find((r) => r.id === cursor);
    switch (e.key) {
      case 'j': case 'ArrowDown': move(1); break;
      case 'k': case 'ArrowUp': move(-1); break;
      case 'g': jump(visible[0]?.id); el.scrollTop = 0; break;
      case 'G': jump(visible.at(-1)?.id); break;
      case 'Enter': case 'l': case 'o': if (cursor) store.open(cursor); break;
      case 'n': newRecord(row && row.kind !== 'campaign' ? row.kind : undefined); break;
      case 'r': if (cursor) renameRecord(cursor); break;
      case 'm': if (cursor) moveRecord(cursor); break;
      case 'd': if (cursor) deleteRecord(cursor); break;
      case 'z': if (row) collapsed[row.kind] = !collapsed[row.kind]; break;
      default: return;
    }
    e.preventDefault();
  }
</script>

<div class="tree" tabindex="-1" bind:this={el} onkeydown={onKey} onfocus={() => (store.focused = 'tree')} role="tree">
  {#each groups as g}
    <button class="group" onclick={() => (collapsed[g.kind] = !collapsed[g.kind])}>
      <span class="caret">{collapsed[g.kind] ? '▸' : '▾'}</span>{g.label}<small>{g.rows.filter((r) => r.depth === 0).length}</small>
    </button>
    {#if !collapsed[g.kind]}
      {#each g.rows as r (r.id)}
        <button class="row" class:current={r.id === store.current} class:cursor={r.id === cursor && store.focused === 'tree'}
          style:padding-left="{1.1 + r.depth * .9}rem" onclick={() => { cursor = r.id; store.open(r.id); }}>{r.title}</button>
      {/each}
    {/if}
  {/each}
</div>

<style>
  .tree { height: 100%; overflow: auto; padding: .4rem 0 2rem; font-size: .85rem; outline: none; }
  button { display: block; width: 100%; text-align: left; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .group { padding: .45rem .6rem .15rem; color: var(--muted); font-size: .7rem; text-transform: uppercase; letter-spacing: .08em; }
  .group small { margin-left: .4rem; color: var(--accent); }
  .caret { display: inline-block; width: .9rem; }
  .row { padding: .1rem .6rem; color: var(--fg-dim); }
  .row:hover { background: var(--bg-hover); }
  .row.current { color: var(--fg); background: var(--sel); }
  .row.cursor { outline: 1px solid var(--accent); outline-offset: -1px; }
</style>
