<script lang="ts">
  import { highlight, orderless } from '../lib/orderless';
  import { store, type PaletteItem } from '../lib/store.svelte';

  let input = $state<HTMLInputElement>();
  let query = $state('');
  let index = $state(0);
  const req = $derived(store.palette);
  let listEl: HTMLUListElement | undefined = $state();

  /** Items of a `search` request, for the latest query answered. */
  let found = $state<PaletteItem[]>([]);
  let searching = $state(false);
  let searchError = $state<string | null>(null);
  let seq = 0;
  let timer: ReturnType<typeof setTimeout> | undefined;

  const results = $derived.by((): { item: PaletteItem; html: string }[] => {
    if (req?.mode === 'search') return found.map((item) => ({ item, html: escape(item.label) }));
    if (req?.mode !== 'pick') return [];
    // orderless: space-separated terms, any order; !x excludes, =x literal, ~x flex
    return orderless(query, req.items).map((r) => ({ item: r.item, html: highlight(r.item.label, r.ranges) }));
  });

  function escape(s: string) {
    return s.replace(/[&<>"]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' })[c]!);
  }

  $effect(() => {
    if (req) {
      query = req.mode === 'pick' ? '' : req.initial;
      index = 0;
      found = [];
      searchError = null;
      queueMicrotask(() => { input?.focus(); input?.select(); });
    }
  });

  $effect(() => {
    query;
    index = 0;
  });

  // search mode: ask the server, debounced; answers to older queries are dropped
  $effect(() => {
    const q = query.trim();
    const r = req;
    if (r?.mode !== 'search') return;
    clearTimeout(timer);
    if (!q) {
      found = [];
      return;
    }
    const mine = ++seq;
    timer = setTimeout(async () => {
      searching = true;
      try {
        const items = await r.search(q);
        if (mine === seq) {
          found = items;
          searchError = null;
        }
      } catch (e) {
        if (mine === seq) searchError = (e as Error).message;
      } finally {
        if (mine === seq) searching = false;
      }
    }, 160);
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
  <div class="palette" class:wide={req.mode === 'search'} role="dialog">
    <div class="prompt">{req.prompt}{#if searching}<span class="busy"> …</span>{/if}</div>
    <input bind:this={input} bind:value={query} onkeydown={onKey} spellcheck="false" autocomplete="off" />
    {#if req.mode !== 'text'}
      <ul bind:this={listEl}>
        {#each results as r, i}
          <li class:sel={i === index}>
            <button onmousedown={(e) => { e.preventDefault(); index = i; run(); }}>
              <span class="line">
                <span class="label">{@html r.html}</span>
                {#if r.item.hint}<span class="hint">{r.item.hint}</span>{/if}
              </span>
              {#if r.item.detailHtml}<span class="detail">{@html r.item.detailHtml}</span>{/if}
            </button>
          </li>
        {:else}
          {#if searchError}<li class="none error">{searchError}</li>
          {:else if req.mode === 'pick' || query.trim()}<li class="none">{searching ? 'Searching…' : 'No match'}</li>{/if}
        {/each}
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
  .palette.wide { width: min(52rem, 94vw); }
  .prompt { padding: .5rem .8rem 0; font-size: .75rem; color: var(--muted); }
  input { width: 100%; padding: .5rem .8rem; background: transparent; border: 0; color: var(--fg); font-size: 1rem; outline: none; border-bottom: 1px solid var(--border); }
  ul { list-style: none; margin: 0; padding: .25rem 0; max-height: 60vh; overflow: auto; }
  li button { display: flex; flex-direction: column; width: 100%; padding: .25rem .8rem; text-align: left; }
  li.sel button { background: var(--sel); }
  .line { display: flex; gap: 1rem; }
  .label { flex: 1; color: var(--fg); }
  .label :global(mark), .detail :global(mark) { background: none; color: var(--accent); font-weight: 700; }
  .hint { color: var(--muted); font-size: .8rem; }
  .detail { color: var(--fg-dim); font-size: .8rem; line-height: 1.35; padding: .1rem 0 .2rem; }
  .none { padding: .3rem .8rem; color: var(--muted); }
  .error { color: var(--error); }
</style>
