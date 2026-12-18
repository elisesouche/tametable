<script lang="ts">
  // The Library tab: browse the books by kind, then their sections. A section
  // opens in the editor like a record; this tab only finds it, and runs the
  // (re-)index.
  import { untrack } from 'svelte';
  import { api } from '../lib/api';
  import { bookDocId } from '../lib/bookdoc';
  import { copyCitation, kindLabel, openExternal, searchLibrary } from '../lib/library';
  import { locLabel } from '../lib/links';
  import { store } from '../lib/store.svelte';
  import type { LibraryJob, LibraryProgress } from '../lib/types';

  let el = $state<HTMLDivElement>();

  interface Row {
    key: string;
    depth: number;
    label: string;
    hint?: string;
    book?: string;
    /** Set on a section row. */
    slug?: string;
    loc?: string;
    group?: string;
  }

  let expanded = $state<Record<string, boolean>>({});
  let cursor = $state<string | null>(null);

  const KIND_ORDER = ['rules', 'lore', 'scenario', 'aid'];

  const groups = $derived.by(() => {
    const books = store.library?.books ?? [];
    const kinds = [...new Set(books.map((b) => b.kind))].sort(
      (a, b) => (KIND_ORDER.indexOf(a) + 1 || 99) - (KIND_ORDER.indexOf(b) + 1 || 99) || a.localeCompare(b),
    );
    return kinds.map((k) => ({ kind: k, books: books.filter((b) => b.kind === k) }));
  });

  const rows = $derived.by((): Row[] => {
    const out: Row[] = [];
    for (const g of groups) {
      const gk = `kind:${g.kind}`;
      out.push({ key: gk, depth: 0, label: kindLabel(g.kind), hint: String(g.books.length), group: gk });
      if (expanded[gk] === false) continue;
      for (const b of g.books) {
        const st = b.stat;
        const hint = st?.error
          ? 'error'
          : st
            ? `${st.units} p.${st.unreadable ? ` · ${st.unreadable} unreadable` : ''}${st.ocr ? ` · ${st.ocr} OCR` : ''}`
            : 'not indexed';
        out.push({ key: `book:${b.id}`, depth: 1, label: b.title, hint, book: b.id });
        if (!expanded[`book:${b.id}`]) continue;
        const sections = store.bookDocs.filter((s) => s.book === b.id);
        if (!sections.length) out.push({ key: `empty:${b.id}`, depth: 2, label: 'No sections yet: press i to index' });
        for (const s of sections) {
          out.push({
            key: `sec:${b.id}:${s.slug}`,
            depth: 2 + s.path.length,
            label: s.title,
            hint: locLabel(s.first_loc, b.page_offset),
            book: b.id,
            slug: s.slug,
            loc: s.first_loc,
          });
        }
      }
    }
    return out;
  });

  const cursorRow = $derived(rows.find((r) => r.key === cursor));
  /** The section open in the editor, to mark it in the list. */
  const openKey = $derived(store.bookDoc ? `sec:${store.bookDoc.book}:${store.bookDoc.section.slug}` : null);

  function toggle(r: Row) {
    const key = r.group ?? (r.book && !r.slug ? `book:${r.book}` : null);
    if (!key) return;
    expanded[key] = r.group?.startsWith('kind:') ? expanded[key] === false : !expanded[key];
  }

  function activate(r: Row | undefined) {
    if (!r) return;
    if (r.group) return toggle(r);
    if (r.slug && r.book) return store.openSection(r.book, r.slug);
    if (r.book) {
      // a book opens at its first section, and shows them
      expanded[`book:${r.book}`] = true;
      const first = store.bookDocs.find((s) => s.book === r.book);
      if (first) store.openSection(first.book, first.slug);
      else store.notify('No sections yet: press i to index the books');
    }
  }

  function move(delta: number) {
    const i = rows.findIndex((r) => r.key === cursor);
    jump(rows[Math.max(0, Math.min(rows.length - 1, (i < 0 ? 0 : i) + delta))]?.key);
  }

  function jump(key: string | undefined) {
    if (key) cursor = key;
    queueMicrotask(() => el?.querySelector('.row.cursor')?.scrollIntoView({ block: 'nearest' }));
  }

  /** `h`: fold the book under the cursor, or go up to its parent row. */
  function up() {
    const r = cursorRow;
    if (!r) return;
    if (r.book && !r.slug && expanded[`book:${r.book}`]) return void (expanded[`book:${r.book}`] = false);
    const i = rows.indexOf(r);
    for (let j = i - 1; j >= 0; j--) if (rows[j].depth < r.depth) return jump(rows[j].key);
  }

  // ------------------------------------------------------------ index
  //
  // Indexing (extraction, OCR, the search index) is run from here, a key
  // away, with the keys listed in the footer (like the scene graph), not
  // from global commands.

  let job = $state<LibraryJob | null>(null);
  let jobShown = $state(false);
  /** What the running build is doing, and for how long (it may be the start-up one). */
  let progress = $state<LibraryProgress | null>(null);
  let elapsed = $state<number | null>(null);

  const clock = (s: number) => `${Math.floor(s / 60)}:${String(s % 60).padStart(2, '0')}`;
  const pct = (done: number, total: number) => (total > 0 ? Math.min(100, Math.round((done / total) * 100)) : 0);
  const bookTitle = (id: string) => store.books.get(id)?.title ?? id;

  async function reindex(force: boolean) {
    try {
      await api.reindex(force);
      jobShown = true;
      void pollJob(true);
    } catch (err) {
      store.notify(`Index: ${(err as Error).message}`);
    }
  }

  let polling = false;
  /** Follow the job until it ends, then reload what it changed. */
  async function pollJob(started = false) {
    if (polling) return;
    polling = true;
    try {
      for (;;) {
        const st = await api.libraryJob().catch(() => null);
        const j = st?.job ?? null;
        // a job started here may be over before the first poll
        const was = job?.running || started;
        started = false;
        job = j;
        progress = st?.progress ?? null;
        elapsed = st?.elapsed ?? null;
        if (j?.running) jobShown = true;
        if (was && j && !j.running) {
          store.notify(`Index: ${j.summary ?? 'done'}`);
          await store.loadLibrary();
        }
        // the start-up build is not a job: it only shows as `building`
        if (!j?.running && !st?.building) {
          if (store.library?.building) await store.loadLibrary();
          break;
        }
        await new Promise((r) => setTimeout(r, 1000));
      }
    } finally {
      polling = false;
    }
  }
  // a build may be running already (the start-up one, or started before a reload)
  $effect(() => {
    if (store.library) untrack(() => void pollJob());
  });

  function onKey(e: KeyboardEvent) {
    if (e.ctrlKey || e.metaKey || e.altKey) return;
    const r = cursorRow;
    let handled = true;
    switch (e.key) {
      case 'i': void reindex(false); break;
      case 'I': void reindex(true); break;
      case 'x':
        if (job?.running) void api.cancelLibraryJob().then(() => pollJob()).catch((err) => store.notify(err.message));
        else jobShown = false;
        break;
      case 'j': case 'ArrowDown': move(1); break;
      case 'k': case 'ArrowUp': move(-1); break;
      case 'g': jump(rows[0]?.key); break;
      case 'G': jump(rows.at(-1)?.key); break;
      case 'Enter': case 'l': activate(r); break;
      case 'Tab': case 'z': if (r) toggle(r.slug ? (rows.find((x) => x.key === `book:${r.book}`) ?? r) : r); break;
      case 'h': up(); break;
      case '/': searchLibrary(); break;
      case 's': searchLibrary(r?.book); break;
      case 'y': if (r?.book) void copyCitation(r.book, r.loc ?? '1'); break;
      case 'o': if (r?.book) void openExternal(r.book, r.loc ?? '1'); break;
      default: handled = false;
    }
    if (handled) {
      e.preventDefault();
      e.stopPropagation();
    }
  }

  $effect(() => {
    store.focusers.library = () => {
      cursor ??= rows.find((r) => r.book)?.key ?? null;
      el?.focus();
    };
  });
</script>

<div class="library" tabindex="-1" bind:this={el} onkeydown={onKey} onfocus={() => (store.focused = 'library')} role="tree" aria-label="Library">
  {#if !store.library}
    <p class="empty">This vault has no library. Point <code>library</code> in <code>.tametable/config.toml</code> at a <code>library.toml</code>.</p>
  {:else}
    <div class="list">
      {#if !store.library.indexed && !progress}
        <p class="note">{store.library.building ? 'Indexing the books…' : 'Not indexed yet: press i to index.'}</p>
      {/if}
      {#each rows as r (r.key)}
        <button
          class="row"
          class:group={!!r.group}
          class:cursor={r.key === cursor && store.focused === 'library'}
          class:current={r.key === openKey || (!!r.book && !r.slug && r.book === store.bookDoc?.book)}
          style:padding-left="{0.6 + r.depth * 0.9}rem"
          onclick={() => { cursor = r.key; activate(r); }}
          title={r.slug && r.book ? bookDocId(r.book, r.slug) : ''}
        >
          <span class="label">{#if r.group}<span class="caret">{expanded[r.group] === false ? '▸' : '▾'}</span>{/if}{r.label}</span>
          {#if r.hint}<small>{r.hint}</small>{/if}
        </button>
      {/each}
    </div>
    {#if progress}
      <div class="progress" role="status">
        <p class="head">
          <strong>{progress.phase === 'extracting' ? 'Reading the books' : progress.phase === 'indexing' ? 'Indexing' : 'Saving the index'}</strong>
          <span>{progress.done} / {progress.books} books{elapsed !== null ? ` · ${clock(elapsed)}` : ''}</span>
        </p>
        <div class="bar"><i style:width="{pct(progress.done, progress.books)}%"></i></div>
        {#each progress.active as a (a.book)}
          <p class="active">
            <span class="name">{bookTitle(a.book)}</span>
            <span class="step">{a.step}{a.total ? ` ${a.done} / ${a.total}` : ''}</span>
          </p>
          {#if a.total}<div class="bar small"><i style:width="{pct(a.done, a.total)}%"></i></div>{/if}
        {/each}
      </div>
    {/if}
    {#if job && jobShown}
      <div class="pane">
        <p><strong>Index</strong>{job.running ? ' — running' : ''}</p>
        {#each job.log.slice(-8) as l}<p class="log">{l}</p>{/each}
        {#if job.summary}<p class:err={job.failed}>{job.summary}</p>{/if}
      </div>
    {/if}
    <p class="keys">
      <kbd>RET</kbd> open · <kbd>TAB</kbd> sections · <kbd>/</kbd> search · <kbd>s</kbd> search this book · <kbd>y</kbd> cite · <kbd>o</kbd> PDF viewer ·
      <kbd>i</kbd> index · <kbd>I</kbd> re-extract all
      {#if job?.running} · <kbd>x</kbd> stop{:else if job && jobShown} · <kbd>x</kbd> hide log{/if}
    </p>
  {/if}
</div>

<style>
  .library { height: 100%; display: flex; flex-direction: column; outline: none; font-size: .85rem; }
  .list { flex: 1; overflow: auto; padding: .4rem 0 1rem; }
  .pane { max-height: 40%; overflow: auto; padding: .3rem .6rem; border-top: 1px solid var(--border); background: var(--bg-alt); font-size: .75rem; }
  .pane p { margin: .1rem 0; }
  .pane .log { color: var(--fg-dim); font-family: var(--font-mono); font-size: .7rem; white-space: pre-wrap; }
  .err { color: var(--error); }
  .progress { padding: .4rem .6rem; border-top: 1px solid var(--border); background: var(--bg-alt); font-size: .75rem; }
  .progress p { margin: .1rem 0; }
  .progress .head { display: flex; justify-content: space-between; gap: .6rem; }
  .progress .head span, .progress .step { color: var(--muted); font-variant-numeric: tabular-nums; white-space: nowrap; }
  .progress .active { display: flex; justify-content: space-between; gap: .6rem; margin-top: .25rem; color: var(--fg-dim); }
  .progress .name { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .bar { height: 4px; background: var(--bg-hover); border-radius: 2px; overflow: hidden; margin: .2rem 0; }
  .bar i { display: block; height: 100%; background: var(--accent); transition: width .4s; }
  .bar.small { height: 3px; }
  .row { display: flex; width: 100%; gap: .6rem; padding: .1rem .6rem; text-align: left; color: var(--fg-dim); }
  .row .label { flex: 1; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .row small { color: var(--muted); font-size: .72rem; white-space: nowrap; }
  .row:hover { background: var(--bg-hover); }
  .row.group { padding-top: .45rem; color: var(--muted); font-size: .7rem; text-transform: uppercase; letter-spacing: .08em; }
  .row.group small { color: var(--accent); }
  .row.current { color: var(--fg); background: var(--sel); }
  .row.cursor { outline: 1px solid var(--accent); outline-offset: -1px; }
  .caret { display: inline-block; width: .9rem; }
  .note, .empty { padding: .4rem .8rem; color: var(--muted); }
  .keys { margin: 0; padding: .25rem .6rem; font-size: .7rem; color: var(--muted); border-top: 1px solid var(--bg-hover); }
</style>
