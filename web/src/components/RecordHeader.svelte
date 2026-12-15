<script lang="ts">
  import { store } from '../lib/store.svelte';
  import { resolve } from '../lib/links';

  const rec = $derived(store.currentRecord);
  const refKeys = $derived(new Set(store.config?.kind.find((k) => k.name === rec?.kind)?.refs ?? []));
  const HIDDEN = new Set(['title', 'aliases', 'tags', 'geo']);

  const refsByKey = $derived.by(() => {
    const m = new Map<string, { id: string | null; target: string; title: string; label: string | null }[]>();
    for (const r of rec?.refs ?? []) {
      const t = resolve(r.target, store.byId);
      const list = m.get(r.key) ?? [];
      list.push({ id: t?.id ?? null, target: r.target, title: t?.title ?? r.target, label: r.condition });
      m.set(r.key, list);
    }
    return m;
  });

  const prev = $derived(
    rec?.kind === 'scene' ? store.graph.edges.filter((e) => e.to === rec.id).map((e) => e.from) : [],
  );

  /** Records with a pin on the map. */
  const located = $derived(new Set(store.places.map((p) => p.properties.id)));

  const plainFields = $derived(
    Object.entries(rec?.fields ?? {}).filter(([k]) => !HIDDEN.has(k) && !refKeys.has(k)),
  );

  function show(v: unknown): string {
    if (Array.isArray(v)) return v.map(show).join(', ');
    if (v && typeof v === 'object') return JSON.stringify(v);
    return String(v);
  }
</script>

{#if rec}
  <header>
    <div class="top">
      <span class="kind">{store.kindLabel(rec.kind)}</span>
      {#if rec.parent}
        <button class="crumb" onclick={() => store.open(rec.parent!)}>{store.byId.get(rec.parent)?.title ?? rec.parent}</button>
        <span class="sep">›</span>
      {/if}
      <h1>{rec.title}</h1>
      <span class="id">{rec.id}</span>
    </div>
    {#if rec.frontmatter_error}
      <div class="err">Frontmatter error: {rec.frontmatter_error}</div>
    {/if}
    <div class="fields">
      {#if prev.length}
        <span class="field"><b>from</b>
          {#each prev as p}<button class="chip" onclick={() => store.open(p)}>{store.byId.get(p)?.title ?? p}</button>{/each}
        </span>
      {/if}
      {#each [...refsByKey] as [key, items]}
        <span class="field"><b>{key}</b>
          {#each items as it}
            <button class="chip" class:broken={!it.id} title={it.label ?? it.target}
              onclick={() => it.id && store.open(it.id)}>{it.title}{#if it.label}<i> · {it.label}</i>{/if}</button>{#if it.id && located.has(it.id)}<button class="loc" title="Show {it.title} on the map" onclick={() => store.showOnMap(it.id!)}>⌖</button>{/if}
          {/each}
        </span>
      {/each}
      {#each plainFields as [k, v]}
        {#if k === 'address' && Array.isArray(rec.fields.geo)}
          <span class="field"><b>{k}</b> <button class="chip" title="Show on the map (SPC m m)" onclick={() => store.showOnMap(rec.id)}>{show(v)}</button></span>
        {:else}
          <span class="field"><b>{k}</b> {show(v)}</span>
        {/if}
      {/each}
      {#if Array.isArray(rec.fields.geo)}
        <span class="field"><b>geo</b> <button class="chip" title="Show on the map (SPC m m)" onclick={() => store.showOnMap(rec.id)}>⌖ {show(rec.fields.geo)}</button></span>
      {/if}
      {#each rec.tags as t}<span class="tag">#{t}</span>{/each}
    </div>
  </header>
{/if}

<style>
  header { padding: .6rem 1.5rem .4rem; border-bottom: 1px solid var(--border); background: var(--bg-alt); }
  .top { display: flex; align-items: baseline; gap: .5rem; flex-wrap: wrap; }
  h1 { font-size: 1.15rem; margin: 0; color: var(--h1); }
  .kind { font-size: .7rem; text-transform: uppercase; letter-spacing: .08em; color: var(--bg); background: var(--accent); padding: .05rem .4rem; border-radius: 3px; }
  .id { color: var(--muted); font-family: var(--font-mono); font-size: .75rem; margin-left: auto; }
  .crumb { color: var(--link); }
  .sep { color: var(--muted); }
  .fields { display: flex; flex-wrap: wrap; gap: .3rem 1rem; margin-top: .35rem; font-size: .85rem; }
  .field b { color: var(--muted); font-weight: 500; margin-right: .25rem; }
  .chip { color: var(--link); margin-right: .35rem; }
  .loc { color: var(--muted); margin: 0 .5rem 0 -.2rem; }
  .loc:hover { color: var(--link); }
  .chip.broken { color: var(--error); text-decoration: line-through; }
  .chip i { color: var(--muted); font-style: normal; }
  .tag { color: var(--h2); }
  .err { color: var(--error); font-size: .8rem; }
</style>
