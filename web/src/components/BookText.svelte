<script lang="ts">
  // A book as its units' text (extracted, or repaired by the LLM or by hand):
  // the only view of text sources, and the way to check a repair against the PDF.
  import { untrack } from 'svelte';
  import { api } from '../lib/api';
  import { locLabel } from '../lib/links';
  import type { Unit } from '../lib/types';

  let {
    book,
    pageOffset = 0,
    loc = $bindable<string | null>(null),
  }: { book: string; pageOffset?: number; loc?: string | null } = $props();

  let scroller = $state<HTMLDivElement>();
  let units = $state<Unit[]>([]);
  let error = $state<string | null>(null);
  let pending: string | null = null;
  const els: HTMLElement[] = [];

  $effect(() => {
    const id = book;
    untrack(() => load(id));
  });

  async function load(id: string) {
    error = null;
    units = [];
    try {
      const got = await api.units(id, undefined, 5000);
      if (id !== book) return;
      units = got;
      queueMicrotask(() => {
        const want = pending ?? loc;
        pending = null;
        if (want) goto(want);
      });
    } catch (e) {
      error = (e as Error).message;
    }
  }

  function onScroll() {
    if (!scroller) return;
    const mid = scroller.scrollTop + scroller.clientHeight / 3;
    let at = 0;
    for (let i = 0; i < els.length; i++) {
      if (els[i] && els[i].offsetTop <= mid) at = i;
      else break;
    }
    if (units[at]) loc = units[at].loc;
  }

  export function goto(target: string) {
    if (!units.length) {
      pending = target;
      return;
    }
    const i = units.findIndex((u) => u.loc === target);
    const el = els[i];
    if (el && scroller) scroller.scrollTop = el.offsetTop - 4;
  }

  /** Move by `delta` units from the current one; `Infinity` goes to the last. */
  export function step(delta: number) {
    if (!units.length) return;
    const i = Math.max(0, units.findIndex((u) => u.loc === loc));
    const j = Number.isFinite(delta) ? Math.max(0, Math.min(units.length - 1, i + delta)) : delta > 0 ? units.length - 1 : 0;
    goto(units[j].loc);
  }

  export function scrollBy(dy: number) {
    scroller?.scrollBy({ top: dy });
  }

  export function pageHeight() {
    return scroller?.clientHeight ?? 600;
  }

  const METHOD: Record<string, string> = { llm: 'transcribed by the LLM', user: 'corrected by hand' };
</script>

<div class="text" bind:this={scroller} onscroll={onScroll}>
  {#if error}<p class="error">{error}</p>{/if}
  {#each units as u, i (u.loc)}
    <section bind:this={els[i]} data-loc={u.loc}>
      <header>
        <span class="loc">{locLabel(u.loc, pageOffset)}</span>
        {#if u.method !== 'extracted'}<span class="badge repaired">{METHOD[u.method]}</span>{/if}
        {#if u.flag && u.method === 'extracted'}
          <span class="badge" class:warn={u.flag !== 'sparse'}>{u.flag === 'sparse' ? 'little text' : `${u.flag}: to repair`}</span>
        {/if}
      </header>
      {#if u.text.trim()}<div class="body">{u.text}</div>{:else}<div class="body none">No text</div>{/if}
    </section>
  {/each}
</div>

<style>
  .text { height: 100%; overflow: auto; padding: .5rem 1rem 3rem; background: var(--bg); }
  section { border-bottom: 1px solid var(--bg-hover); padding: .4rem 0 .8rem; }
  header { display: flex; gap: .6rem; align-items: baseline; font-size: .75rem; color: var(--muted); margin-bottom: .3rem; }
  .loc { color: var(--accent); font-family: var(--font-mono); }
  .badge { padding: 0 .35rem; border-radius: 3px; background: var(--bg-alt); }
  .badge.repaired { color: var(--cite); }
  .badge.warn { color: var(--warn); background: var(--warn-bg); }
  .body { white-space: pre-wrap; font-size: .88rem; line-height: 1.45; }
  .none { color: var(--muted); font-style: italic; }
  .error { color: var(--error); }
</style>
