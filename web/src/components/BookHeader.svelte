<script lang="ts">
  // The header of a book section, where a record shows its title and fields:
  // the book and chapters above it, the page under the cursor, and the way
  // to the PDF.
  import { copyCitation, openExternal, stepSection } from '../lib/library';
  import { locLabel } from '../lib/links';
  import { store } from '../lib/store.svelte';

  const doc = $derived(store.bookDoc);
  const book = $derived(doc ? store.books.get(doc.book) : undefined);
  const page = $derived(store.bookPage ?? doc?.section.first_loc ?? null);
</script>

{#if doc && book}
  <header>
    <div class="top">
      <span class="kind">{book.title}</span>
      {#each doc.section.path as p}
        <span class="crumb">{p}</span><span class="sep">›</span>
      {/each}
      <h1>{doc.section.title}</h1>
      <span class="id">{doc.index + 1} / {doc.count}</span>
    </div>
    <div class="fields">
      {#if page}<span class="field"><b>page</b> {locLabel(page, book.page_offset)}{#if book.pdf && book.page_offset} <i>(PDF {page})</i>{/if}</span>{/if}
      <span class="field"><b>pages</b> {locLabel(doc.section.first_loc, book.page_offset)} – {locLabel(doc.section.last_loc, book.page_offset)}</span>
      {#if doc.prev}<button class="chip" onclick={() => stepSection(-1)} title="Previous section (SPC l p)">‹ {doc.prev.title}</button>{/if}
      {#if doc.next}<button class="chip" onclick={() => stepSection(1)} title="Next section (SPC l n)">{doc.next.title} ›</button>{/if}
      {#if page}<button class="chip" onclick={() => copyCitation(doc.book, page)} title="Copy a citation (SPC l y)">cite</button>{/if}
      {#if book.pdf && page}<button class="chip" onclick={() => openExternal(doc.book, page)} title="Open the PDF at this page (SPC l o)">open PDF</button>{/if}
    </div>
  </header>
{/if}

<style>
  header { padding: .6rem 1.5rem .4rem; border-bottom: 1px solid var(--border); background: var(--bg-alt); }
  .top { display: flex; align-items: baseline; gap: .5rem; flex-wrap: wrap; }
  h1 { font-size: 1.15rem; margin: 0; color: var(--h1); }
  .kind { font-size: .7rem; text-transform: uppercase; letter-spacing: .08em; color: var(--bg); background: var(--cite); padding: .05rem .4rem; border-radius: 3px; }
  .id { color: var(--muted); font-family: var(--font-mono); font-size: .75rem; margin-left: auto; }
  .crumb { color: var(--fg-dim); }
  .sep { color: var(--muted); }
  .fields { display: flex; flex-wrap: wrap; gap: .3rem 1rem; margin-top: .35rem; font-size: .85rem; }
  .field b { color: var(--muted); font-weight: 500; margin-right: .25rem; }
  .field i { color: var(--muted); font-style: normal; }
  .chip { color: var(--link); }
  .chip:hover { text-decoration: underline; }
</style>
