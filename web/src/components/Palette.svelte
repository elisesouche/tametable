<script lang="ts">
  import fuzzysort from 'fuzzysort';
  import { store, type PaletteItem } from '../lib/store.svelte';

  let input = $state<HTMLInputElement>();
  let query = $state('');
  let index = $state(0);
  const req = $derived(store.palette);
  let listEl: HTMLUListElement | undefined = $state();

  const results = $derived.by((): { item: PaletteItem; html: string }[] => {
    if (req?.mode !== 'pick') return [];
    if (!query.trim()) return req.items.slice(0, 200).map((item) => ({ item, html: escape(item.label) }));
    return fuzzysort
      .go(query, req.items, { keys: ['label', 'search'], limit: 100, threshold: 0.2 })
      .map((r) => ({ item: r.obj, html: r[0].highlight('<mark>', '</mark>') || escape(r.obj.label) }));
  });

  function escape(s: string) {
    return s.replace(/[&<>"']/g, (c) => `&#${c.charCodeAt(0)};`);
  }

  $effect(() => {
    if (req) {
      query = req.mode === 'text' ? req.initial : '';
      index = 0;
      queueMicrotask(() => { input?.focus(); input?.select(); });
    }
  });

  $effect(() => {
    query;
    index = 0;
  });

  $effect(() => {
    index;
    listEl?.querySelector('.sel')?.scrollIntoView({ block: 'nearest' });
  });

  function close(cancelled = true) {
    const r = store.palette;
    store.palette = null;
    if (cancelled && r?.mode === 'text') r.cancel();
    queueMicrotask(() => store.focusers[store.focused]?.());
  }

  function run() {
    const r = store.palette;
    if (!r) return;
    if (r.mode === 'text') {
      const t = query.trim();
      store.palette = null;
      if (t) void r.submit(t);
      else r.cancel();
      queueMicrotask(() => store.focusers[store.focused]?.());
      return;
    }
    const it = results[index]?.item;
    close(false);
    if (it) void it.run();
  }

  function onKey(e: KeyboardEvent) {
    const n = results.length;
    const down = e.key === 'ArrowDown' || (e.ctrlKey && (e.key === 'n' || e.key === 'j'));
    const up = e.key === 'ArrowUp' || (e.ctrlKey && (e.key === 'p' || e.key === 'k'));
    if (e.key === 'Escape' || (e.ctrlKey && e.key === 'g')) close();
    else if (e.key === 'Enter') run();
    else if (down && n) index = (index + 1) % n;
    else if (up && n) index = (index - 1 + n) % n;
    else return;
    e.preventDefault();
    e.stopPropagation();
  }
</script>

{#if req}
  <div class="backdrop" onmousedown={() => close()} role="presentation"></div>
  <div class="palette" role="dialog">
    <div class="prompt">{req.prompt}</div>
    <input bind:this={input} bind:value={query} onkeydown={onKey} spellcheck="false" autocomplete="off" />
    {#if req.mode === 'pick'}
      <ul bind:this={listEl}>
        {#each results as r, i}
          <li class:sel={i === index}>
            <button onmousedown={(e) => { e.preventDefault(); index = i; run(); }}>
              <span class="label">{@html r.html}</span>
              {#if r.item.hint}<span class="hint">{r.item.hint}</span>{/if}
            </button>
          </li>
        {:else}<li class="none">No match</li>{/each}
      </ul>
    {/if}
  </div>
{/if}

<style>
  .backdrop { position: fixed; inset: 0; background: rgba(0, 0, 0, .35); z-index: 50; }
  .palette {
    position: fixed; top: 12vh; left: 50%; transform: translateX(-50%); width: min(40rem, 92vw);
    background: var(--bg-alt); border: 1px solid var(--border); border-radius: 6px; z-index: 51;
    box-shadow: 0 10px 40px rgba(0, 0, 0, .5); overflow: hidden;
  }
  .prompt { padding: .5rem .8rem 0; font-size: .75rem; color: var(--muted); }
  input { width: 100%; padding: .5rem .8rem; background: transparent; border: 0; color: var(--fg); font-size: 1rem; outline: none; border-bottom: 1px solid var(--border); }
  ul { list-style: none; margin: 0; padding: .25rem 0; max-height: 50vh; overflow: auto; }
  li button { display: flex; width: 100%; padding: .25rem .8rem; text-align: left; gap: 1rem; }
  li.sel button { background: var(--sel); }
  .label { flex: 1; color: var(--fg); }
  .label :global(mark) { background: none; color: var(--accent); font-weight: 700; }
  .hint { color: var(--muted); font-size: .8rem; }
  .none { padding: .3rem .8rem; color: var(--muted); }
</style>
