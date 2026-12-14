<script lang="ts">
  // The Library tab: browse the books (by kind, with their tables of contents
  // and the glossary), then read one, as its PDF or its text.
  import { untrack } from 'svelte';
  import { api } from '../lib/api';
  import { locLabel } from '../lib/links';
  import { copyCitation, kindLabel, searchLibrary } from '../lib/library';
  import { store } from '../lib/store.svelte';
  import type { Book, EnrichReport, EntityHit, LibraryJob, Section, TocEntry } from '../lib/types';
  import BookPdf from './BookPdf.svelte';
  import BookText from './BookText.svelte';

  let el = $state<HTMLDivElement>();
  let view = $state<'browse' | 'read'>('browse');

  // ------------------------------------------------------------ browser

  interface Row {
    key: string;
    depth: number;
    label: string;
    hint?: string;
    detail?: string;
    book?: string;
    loc?: string | null;
    group?: string;
  }

  let expanded = $state<Record<string, boolean>>({});
  let tocs = $state<Record<string, { toc: TocEntry[]; sections: Section[] }>>({});
  let entities = $state<EntityHit[] | null>(null);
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
        const hint = st?.error ? 'error' : st ? `${st.units} p.${st.unrepaired ? ` · ${st.unrepaired} to repair` : ''}` : 'not indexed';
        out.push({ key: `book:${b.id}`, depth: 1, label: b.title, hint, book: b.id, loc: null });
        if (!expanded[`book:${b.id}`]) continue;
        const t = tocs[b.id];
        if (!t) out.push({ key: `loading:${b.id}`, depth: 2, label: 'Loading…' });
        else if (!t.toc.length) out.push({ key: `empty:${b.id}`, depth: 2, label: 'No table of contents yet' });
        for (const [i, e] of (t?.toc ?? []).entries()) {
          const s = t.sections.find((s) => s.start === e.start && s.title === e.title);
          out.push({
            key: `toc:${b.id}:${i}`,
            depth: 1 + e.level,
            label: e.title,
            hint: locLabel(e.start, b.page_offset),
            detail: s?.summary,
            book: b.id,
            loc: e.start,
          });
        }
      }
    }
    out.push({ key: 'glossary', depth: 0, label: 'Glossary', hint: entities ? String(entities.length) : '', group: 'glossary' });
    if (expanded.glossary) {
      if (!entities) out.push({ key: 'loading:glossary', depth: 1, label: 'Loading…' });
      else if (!entities.length) out.push({ key: 'empty:glossary', depth: 1, label: 'No glossary yet (e, then s: summaries + glossary)' });
      for (const [i, e] of (entities ?? []).entries()) {
        out.push({
          key: `entity:${i}`,
          depth: 1,
          label: e.name,
          hint: `${e.type} · ${store.books.get(e.book)?.title ?? e.book}`,
          detail: [e.aliases.length ? `(${e.aliases.join(', ')})` : '', e.note].filter(Boolean).join(' '),
          book: e.book,
          loc: e.locs[0] ?? null,
        });
      }
    }
    return out;
  });

  const cursorRow = $derived(rows.find((r) => r.key === cursor));

  async function toggle(r: Row) {
    const key = r.group ?? (r.book && r.loc === null ? `book:${r.book}` : null);
    if (!key) return;
    const open = r.group?.startsWith('kind:') ? expanded[key] === false : !expanded[key];
    expanded[key] = open;
    if (!open) return;
    if (key === 'glossary' && !entities) entities = await api.entities().catch(() => []);
    if (r.book && !tocs[r.book]) {
      const id = r.book;
      tocs[id] = await api.toc(id).catch(() => ({ toc: [], sections: [] }));
    }
  }

  function activate(r: Row | undefined) {
    if (!r) return;
    if (r.group) return void toggle(r);
    if (r.book) store.openBook(r.book, r.loc ?? null);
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
    if (r.book && r.loc === null && expanded[`book:${r.book}`]) return void (expanded[`book:${r.book}`] = false);
    const i = rows.indexOf(r);
    for (let j = i - 1; j >= 0; j--) if (rows[j].depth < r.depth) return jump(rows[j].key);
  }

  // ------------------------------------------------------------ actions
  //
  // Index and enrich are run from here, a key away, with the possible keys
  // listed in the footer (like the scene graph), not from global commands.

  const STAGES: Record<string, { stage?: string; label: string }> = {
    r: { stage: 'repair', label: 'repair pages' },
    t: { stage: 'toc', label: 'contents' },
    s: { stage: 'sections', label: 'summaries + glossary' },
    a: { label: 'all stages' },
  };

  interface Menu {
    book?: string;
    key?: string;
    force: boolean;
    budget?: number;
    estimate?: { report: EnrichReport; log: string[] } | { error: string } | 'loading';
  }
  let menu = $state<Menu | null>(null);
  let job = $state<LibraryJob | null>(null);
  let jobShown = $state(false);

  const scopeLabel = (book?: string) => (book ? (store.books.get(book)?.title ?? book) : 'all books');

  async function estimate() {
    const m = menu;
    if (!m?.key) return;
    m.estimate = 'loading';
    try {
      const r = await api.enrich({ book: m.book, stage: STAGES[m.key].stage, dry_run: true, force: m.force });
      if (menu === m) m.estimate = { report: r.report!, log: r.log ?? [] };
    } catch (err) {
      if (menu === m) m.estimate = { error: (err as Error).message };
    }
  }

  async function runEnrich() {
    const m = menu;
    if (!m?.key || typeof m.estimate !== 'object' || 'error' in m.estimate || !m.estimate.report.calls) return;
    try {
      await api.enrich({ book: m.book, stage: STAGES[m.key].stage, force: m.force, budget_usd: m.budget });
      menu = null;
      jobShown = true;
      void pollJob(true);
    } catch (err) {
      store.notify(`Enrich: ${(err as Error).message}`);
    }
  }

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
        const j = (await api.libraryJob().catch(() => ({ job: null }))).job;
        // a job started here may be over before the first poll
        const was = job?.running || started;
        started = false;
        job = j;
        if (j?.running) jobShown = true;
        if (was && j && !j.running) {
          store.notify(`${j.kind === 'index' ? 'Index' : 'Enrich'}: ${j.summary ?? 'done'}`);
          tocs = {};
          entities = null;
          await store.loadLibrary();
        }
        if (!j?.running) break;
        await new Promise((r) => setTimeout(r, 1000));
      }
    } finally {
      polling = false;
    }
  }
  // a task may be running already (started before a reload)
  $effect(() => {
    if (store.library) untrack(() => void pollJob());
  });

  /** Keys of the enrich menu; true when handled. */
  function menuKey(e: KeyboardEvent): boolean {
    const m = menu!;
    if (e.key === 'Escape' || e.key === 'q') return ((menu = null), true);
    if (!m.key) {
      if (!STAGES[e.key]) return true;
      m.key = e.key;
      void estimate();
      return true;
    }
    switch (e.key) {
      case 'Enter': void runEnrich(); break;
      case 'f': m.force = !m.force; void estimate(); break;
      case 'b':
        void store.ask('Budget in USD (empty: none)', m.budget ? String(m.budget) : '').then((t) => {
          if (t === null || menu !== m) return;
          const n = parseFloat(t.replace(',', '.'));
          m.budget = Number.isFinite(n) && n > 0 ? n : undefined;
          el?.focus();
        });
        break;
      case 'h': case 'Backspace': m.key = undefined; m.estimate = undefined; break;
    }
    return true;
  }

  function browseKey(e: KeyboardEvent): boolean {
    if (menu) return menuKey(e);
    const r = cursorRow;
    switch (e.key) {
      case 'i': void reindex(false); break;
      case 'I': void reindex(true); break;
      case 'e': menu = { book: r?.book, force: false }; break;
      case 'x':
        if (job?.running) void api.cancelLibraryJob().then(() => pollJob()).catch((err) => store.notify(err.message));
        else jobShown = false;
        break;
      case 'j': case 'ArrowDown': move(1); break;
      case 'k': case 'ArrowUp': move(-1); break;
      case 'g': jump(rows[0]?.key); break;
      case 'G': jump(rows.at(-1)?.key); break;
      case 'Enter': case 'l': case 'o': activate(r); break;
      case 'Tab': case 'z': if (r) void toggle(r.group || r.loc === null ? r : rows.find((x) => x.key === `book:${r.book}`)!); break;
      case 'h': up(); break;
      case '/': searchLibrary(); break;
      case 'y': if (r?.book) void copyCitation(r.book, r.loc ?? '1'); break;
      case 'r': if (current) view = 'read'; break;
      default: return false;
    }
    return true;
  }

  // ------------------------------------------------------------ reader

  let current = $state<Book | null>(null);
  let mode = $state<'pdf' | 'text'>('pdf');
  let page = $state(1);
  let pages = $state(0);
  let textLoc = $state<string | null>(null);
  let zoom = $state(1);
  let pdfView = $state<BookPdf>();
  let textView = $state<BookText>();
  /** Last place read in each book, to come back to it. */
  const positions = new Map<string, string>();
  let pendingG = false;

  const loc = $derived(mode === 'pdf' ? String(page) : textLoc);
  const section = $derived.by(() => {
    const t = current ? tocs[current.id]?.toc : undefined;
    if (!t?.length || !loc || !/^\d+$/.test(loc)) return null;
    let best: TocEntry | null = null;
    for (const e of t) if (/^\d+$/.test(e.start) && Number(e.start) <= Number(loc)) best = e;
    return best;
  });

  // a book (and place) asked for: store.openBook
  $effect(() => {
    const f = store.bookFocus;
    if (!f) return;
    untrack(() => open(f.book, f.loc));
  });

  function open(id: string, at: string | null) {
    const b = store.books.get(id);
    if (!b) return;
    if (current && loc) positions.set(current.id, loc);
    const target = at ?? positions.get(id) ?? (b.pdf ? '1' : null);
    if (current?.id !== id) {
      current = b;
      mode = b.pdf ? 'pdf' : 'text';
      page = target && /^\d+$/.test(target) ? Number(target) : 1;
      textLoc = target;
      if (!tocs[id]) api.toc(id).then((t) => (tocs[id] = t)).catch(() => {});
    }
    view = 'read';
    cursor = `book:${id}`;
    queueMicrotask(() => {
      if (!target) return;
      if (mode === 'pdf' && /^\d+$/.test(target)) pdfView?.goto(Number(target));
      else textView?.goto(target);
    });
  }

  function reader() {
    return mode === 'pdf' ? pdfView : textView;
  }

  /** Next/previous page (`±1`), first (`-Infinity`) or last (`Infinity`). */
  function stepPage(delta: number) {
    if (mode === 'text') return textView?.step(delta);
    const n = Number.isFinite(delta) ? page + delta : delta > 0 ? pages : 1;
    pdfView?.goto(Math.max(1, Math.min(pages || 1, n)));
  }

  /** `t`: switch between the PDF and the text, at the same place. */
  function toggleMode() {
    if (!current?.pdf) return store.notify('This book has no PDF: text only');
    const at = loc;
    mode = mode === 'pdf' ? 'text' : 'pdf';
    queueMicrotask(() => {
      if (!at) return;
      if (mode === 'pdf') pdfView?.goto(Number(at) || 1);
      else textView?.goto(at);
    });
  }

  function tocJump() {
    if (!current) return;
    const b = current;
    const t = tocs[b.id]?.toc ?? [];
    if (!t.length) return store.notify('No table of contents yet (tametable library enrich)');
    store.pick(
      `Sections of ${b.title}`,
      t.map((e) => ({
        label: `${'  '.repeat(Math.max(0, e.level - 1))}${e.title}`,
        hint: locLabel(e.start, b.page_offset),
        run: () => open(b.id, e.start),
      })),
    );
  }

  function readKey(e: KeyboardEvent): boolean {
    const r = reader();
    const half = () => (r?.pageHeight() ?? 600) / 2;
    if (e.key !== 'g') pendingG = false;
    switch (e.key) {
      case 'j': case 'ArrowDown': r?.scrollBy(60); break;
      case 'k': case 'ArrowUp': r?.scrollBy(-60); break;
      case 'd': r?.scrollBy(half()); break;
      case 'u': r?.scrollBy(-half()); break;
      case 'J': case 'n': stepPage(1); break;
      case 'K': case 'p': stepPage(-1); break;
      case 'g':
        if (pendingG) stepPage(-Infinity);
        pendingG = !pendingG;
        break;
      case 'G': stepPage(Infinity); break;
      case '+': case '=': zoom = Math.min(4, zoom * 1.15); break;
      case '-': zoom = Math.max(0.3, zoom / 1.15); break;
      case '0': zoom = 1; break;
      case 't': toggleMode(); break;
      case 'o': tocJump(); break;
      case '/': if (current) searchLibrary(current.id); break;
      case 'y': if (current && loc) void copyCitation(current.id, loc); break;
      case 'q': case 'Escape': case 'b': back(); break;
      default: return false;
    }
    return true;
  }

  function back() {
    if (current && loc) positions.set(current.id, loc);
    view = 'browse';
    if (current) jump(`book:${current.id}`);
  }

  // ------------------------------------------------------------ keys and focus

  $effect(() => {
    store.focusers.library = () => {
      cursor ??= rows.find((r) => r.book)?.key ?? null;
      el?.focus();
    };
  });

  function onKey(e: KeyboardEvent) {
    if (e.ctrlKey || e.metaKey || e.altKey) return;
    if (view === 'read' ? readKey(e) : browseKey(e)) {
      e.preventDefault();
      e.stopPropagation();
    }
  }
</script>


<div class="library" tabindex="-1" bind:this={el} onkeydown={onKey} onfocus={() => (store.focused = 'library')} role="tree" aria-label="Library">
  {#if !store.library}
    <p class="empty">This vault has no library. Point <code>library</code> in <code>.tametable/config.toml</code> at a <code>library.toml</code>.</p>
  {:else}
    <div class="browse" class:hidden={view !== 'browse'}>
      <div class="list">
      {#if !store.library.indexed}
        <p class="note">{store.library.building ? 'Indexing the books…' : 'Not indexed yet: press i to index.'}</p>
      {/if}
      {#each rows as r (r.key)}
        <button
          class="row"
          class:group={!!r.group}
          class:cursor={r.key === cursor && store.focused === 'library'}
          class:current={!!r.book && r.loc === null && r.book === current?.id}
          style:padding-left="{0.6 + r.depth * 0.9}rem"
          onclick={() => { cursor = r.key; activate(r); }}
          title={r.detail ?? ''}
        >
          <span class="label">{#if r.group}<span class="caret">{expanded[r.group] === false || (r.group === 'glossary' && !expanded.glossary) ? '▸' : '▾'}</span>{/if}{r.label}</span>
          {#if r.hint}<small>{r.hint}</small>{/if}
        </button>
        {#if r.key === cursor && r.detail && store.focused === 'library'}<p class="detail" style:padding-left="{1.5 + r.depth * 0.9}rem">{r.detail}</p>{/if}
      {/each}
      </div>
      {#if menu && typeof menu.estimate === 'object'}
        <div class="pane">
          {#if 'error' in menu.estimate}
            <p class="err">{menu.estimate.error}</p>
          {:else}
            <p><strong>{menu.estimate.report.calls} call(s)</strong>, ~{Math.round(menu.estimate.report.input_chars / 4000)}k tokens of text in{menu.force ? ', forced' : ''}{menu.budget ? `, budget $${menu.budget}` : ''}</p>
            {#each menu.estimate.log as l}<p class="log">{l}</p>{/each}
          {/if}
        </div>
      {:else if job && jobShown}
        <div class="pane">
          <p><strong>{job.kind === 'index' ? 'Index' : 'Enrich'} · {scopeLabel(job.scope === 'all books' ? undefined : job.scope)}</strong>{job.running ? ' — running' : ''}</p>
          {#each job.log.slice(-8) as l}<p class="log">{l}</p>{/each}
          {#if job.summary}<p class:err={job.failed}>{job.summary}</p>{/if}
        </div>
      {/if}
      <p class="keys">
        {#if menu && !menu.key}
          Enrich <strong>{scopeLabel(menu.book)}</strong>:
          {#each Object.entries(STAGES) as [k, s], i}{i ? ' · ' : ' '}<kbd>{k}</kbd> {s.label}{/each}
          · <kbd>Esc</kbd> cancel
        {:else if menu}
          Enrich <strong>{scopeLabel(menu.book)}</strong>, {STAGES[menu.key!].label}:
          {#if menu.estimate === 'loading'}estimating…
          {:else if typeof menu.estimate === 'object' && 'report' in menu.estimate && menu.estimate.report.calls}<kbd>RET</kbd> run ·
          {:else}nothing to run ·{/if}
          <kbd>f</kbd> force: {menu.force ? 'on' : 'off'} · <kbd>b</kbd> budget: {menu.budget ? `$${menu.budget}` : 'none'} · <kbd>h</kbd> stage · <kbd>Esc</kbd> cancel
        {:else}
          <kbd>RET</kbd> read · <kbd>TAB</kbd> contents · <kbd>/</kbd> search · <kbd>y</kbd> cite · <kbd>r</kbd> reader ·
          <kbd>i</kbd> index · <kbd>I</kbd> re-extract all · <kbd>e</kbd> enrich{cursorRow?.book ? ' this book' : ''}…
          {#if job?.running} · <kbd>x</kbd> stop{:else if job && jobShown} · <kbd>x</kbd> hide log{/if}
        {/if}
      </p>
    </div>
    {#if current}
      <div class="read" class:hidden={view !== 'read'}>
        <header>
          <button class="back" onclick={back} title="Back to the books (q)">‹</button>
          <strong>{current.title}</strong>
          <span class="where">
            {#if loc}{locLabel(loc, current.page_offset)}{#if mode === 'pdf' && current.page_offset} (PDF {loc}){/if}{/if}
            {#if mode === 'pdf' && pages} / {pages}{/if}
          </span>
          {#if section}<span class="section">{section.title}</span>{/if}
          <span class="mode">{mode === 'pdf' ? 'PDF' : 'text'}</span>
        </header>
        <div class="view">
          {#if mode === 'pdf'}
            <BookPdf bind:this={pdfView} book={current.id} {zoom} bind:page bind:pages />
          {:else}
            <BookText bind:this={textView} book={current.id} pageOffset={current.page_offset} bind:loc={textLoc} />
          {/if}
        </div>
        <p class="keys"><kbd>j k d u</kbd> scroll · <kbd>J K</kbd> page · <kbd>gg G</kbd> · <kbd>+ - 0</kbd> zoom · <kbd>t</kbd> PDF/text · <kbd>o</kbd> contents · <kbd>/</kbd> search · <kbd>y</kbd> cite · <kbd>q</kbd> books</p>
      </div>
    {/if}
  {/if}
</div>

<style>
  .library { height: 100%; display: flex; flex-direction: column; outline: none; font-size: .85rem; }
  .browse { flex: 1; display: flex; flex-direction: column; min-height: 0; }
  .list { flex: 1; overflow: auto; padding: .4rem 0 1rem; }
  .pane { max-height: 40%; overflow: auto; padding: .3rem .6rem; border-top: 1px solid var(--border); background: var(--bg-alt); font-size: .75rem; }
  .pane p { margin: .1rem 0; }
  .pane .log { color: var(--fg-dim); font-family: var(--font-mono); font-size: .7rem; white-space: pre-wrap; }
  .err { color: var(--error); }
  .keys strong { color: var(--fg); font-weight: 600; }
  .hidden { display: none !important; }
  .row { display: flex; width: 100%; gap: .6rem; padding: .1rem .6rem; text-align: left; color: var(--fg-dim); }
  .row .label { flex: 1; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .row small { color: var(--muted); font-size: .72rem; white-space: nowrap; }
  .row:hover { background: var(--bg-hover); }
  .row.group { padding-top: .45rem; color: var(--muted); font-size: .7rem; text-transform: uppercase; letter-spacing: .08em; }
  .row.group small { color: var(--accent); }
  .row.current { color: var(--fg); background: var(--sel); }
  .row.cursor { outline: 1px solid var(--accent); outline-offset: -1px; }
  .caret { display: inline-block; width: .9rem; }
  .detail { margin: .1rem .6rem .3rem; color: var(--fg-dim); font-size: .78rem; line-height: 1.35; }
  .note, .empty { padding: .4rem .8rem; color: var(--muted); }
  .read { flex: 1; display: flex; flex-direction: column; min-height: 0; }
  .read header { display: flex; gap: .7rem; align-items: baseline; padding: .3rem .6rem; border-bottom: 1px solid var(--border); background: var(--bg-alt); white-space: nowrap; overflow: hidden; }
  .read header strong { overflow: hidden; text-overflow: ellipsis; }
  .back { color: var(--accent); font-size: 1rem; }
  .where { color: var(--accent); font-family: var(--font-mono); font-size: .78rem; }
  .section { color: var(--fg-dim); overflow: hidden; text-overflow: ellipsis; }
  .mode { margin-left: auto; color: var(--muted); font-size: .72rem; }
  .view { flex: 1; min-height: 0; }
  .keys { margin: 0; padding: .25rem .6rem; font-size: .7rem; color: var(--muted); border-top: 1px solid var(--bg-hover); }
</style>
