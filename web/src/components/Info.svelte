<script lang="ts">
  import { api, fileUrl } from '../lib/api';
  import { isImage, plainText } from '../lib/links';
  import { store } from '../lib/store.svelte';
  import type { BookCite, Mention, Summary } from '../lib/types';

  let el: HTMLDivElement;
  let backlinks = $state<Summary[]>([]);
  let mentions = $state<Mention[]>([]);
  const rec = $derived(store.currentRecord);
  const bookDoc = $derived(store.bookDoc);
  let cites = $state<BookCite[]>([]);
  /** The sections of the open book, to move around in it. */
  const siblings = $derived(bookDoc ? store.bookDocs.filter((s) => s.book === bookDoc.book) : []);
  // the id alone: autosaves replace `rec` but change neither list
  const id = $derived(rec?.id);
  const issues = $derived(
    store.issues.filter((i) => (i.type === 'broken-link' && i.from === rec?.id) || ('id' in i && i.id === rec?.id)),
  );
  /** Mentions grouped by the record they are in. */
  const mentionsBy = $derived.by(() => {
    const by = new Map<string, Mention[]>();
    for (const m of mentions) by.set(m.from, [...(by.get(m.from) ?? []), m]);
    return by;
  });

  $effect(() => {
    const target = id;
    const _ = store.records; // refresh with the vault
    if (!target) return;
    const current = () => store.currentRecord?.id === target;
    api.backlinks(target).then((b) => current() && (backlinks = b)).catch(() => (backlinks = []));
    api.mentions(target).then((m) => current() && (mentions = m)).catch(() => (mentions = []));
  });

  /** Turn a mention into a link; the vault change message then refreshes both lists. */
  async function linkMention(m: Mention) {
    if (!id) return;
    try {
      await api.linkMention({ from: m.from, target: id, start: m.start, end: m.end });
      mentions = mentions.filter((x) => x.from !== m.from);
      store.notify(`Linked in ${store.byId.get(m.from)?.title ?? m.from}`);
    } catch (e) {
      store.notify(`Cannot link: ${(e as Error).message}`);
      mentions = await api.mentions(id).catch(() => []);
    }
  }

  // the records citing a page of the open section
  $effect(() => {
    const d = bookDoc;
    const _ = store.records;
    if (!d) return void (cites = []);
    const same = () => store.bookDoc?.book === d.book && store.bookDoc.section.slug === d.section.slug;
    api.bookCitations(d.book, d.section.slug).then((c) => same() && (cites = c)).catch(() => (cites = []));
  });

  $effect(() => {
    store.focusers.backlinks = () => el?.focus();
  });
</script>

<div class="info" tabindex="-1" bind:this={el} onfocus={() => (store.focused = 'backlinks')}>
  {#if bookDoc}
    <section>
      <h3>Cited in <small>{cites.length}</small></h3>
      {#each cites as c}
        <button onclick={() => store.open(c.id)}>{c.title} <small>{store.kindLabel(c.kind)}</small></button>
      {:else}<p class="empty">No record cites this section</p>{/each}
    </section>
    <section class="wide">
      <h3>Sections of the book <small>{siblings.length}</small></h3>
      {#each siblings as s (s.slug)}
        <button class:here={s.slug === bookDoc.section.slug} style:padding-left="{s.path.length * .75}rem" onclick={() => store.openSection(s.book, s.slug)}>{s.title}</button>
      {/each}
    </section>
  {:else if rec}
    <section>
      <h3>Backlinks <small>{backlinks.length}</small></h3>
      {#each backlinks as b}
        <button onclick={() => store.open(b.id)}>{b.title} <small>{store.kindLabel(b.kind)}</small></button>
      {:else}<p class="empty">None</p>{/each}
    </section>
    {#if mentions.length}
      <section class="wide">
        <h3>Unlinked mentions <small>{mentions.length}</small></h3>
        {#each mentionsBy as [from, ms] (from)}
          <div class="mentions">
            <button onclick={() => store.open(from)}>{store.byId.get(from)?.title ?? from}</button>
            {#each ms as m (m.start)}
              <div class="mention">
                <button class="ctx" title="Open at line {m.line}" onclick={() => store.openAt(m.from, { line: m.line - 1 })}>{plainText(m.before, store.byId)}<mark>{m.text}</mark>{plainText(m.after, store.byId)}</button>
                <button class="act" onclick={() => linkMention(m)} title="Turn this mention into a link">link</button>
              </div>
            {/each}
          </div>
        {/each}
      </section>
    {/if}
    {#if rec.children.length}
      <section>
        <h3>Sub-notes <small>{rec.children.length}</small></h3>
        {#each rec.children as c}
          <button onclick={() => store.open(c)}>{store.byId.get(c)?.title ?? c}</button>
        {/each}
      </section>
    {/if}
    {#if rec.headings.length > 1}
      <section>
        <h3>Outline</h3>
        {#each rec.headings as h}
          <button class="h" style:padding-left="{(h.level - 1) * .75}rem" title="Go to this heading" onclick={() => store.openAt(rec.id, { line: h.line })}>{h.text}</button>
        {/each}
      </section>
    {/if}
    {#if rec.attachments.length}
      <section class="wide">
        <h3>Attachments <small>{rec.attachments.length}</small></h3>
        <div class="thumbs">
          {#each rec.attachments as a}
            <a href={fileUrl(a)} target="_blank" rel="noopener" title={a}>
              {#if isImage(a)}<img src={fileUrl(a)} alt={a} loading="lazy" />{:else}<span>{a.split('/').pop()}</span>{/if}
            </a>
          {/each}
        </div>
      </section>
    {/if}
    {#if issues.length}
      <section>
        <h3 class="bad">Issues</h3>
        {#each issues as i}<p class="bad">{i.type === 'broken-link' ? `Broken link [[${i.target}]]` : i.type}</p>{/each}
      </section>
    {/if}
  {/if}
</div>

<style>
  .info { display: flex; flex-wrap: wrap; align-content: flex-start; gap: 1rem 1.5rem; padding: .5rem 1rem; overflow: auto; height: 100%; font-size: .85rem; outline: none; background: var(--bg-alt); }
  section { min-width: 10rem; max-width: 18rem; }
  section.wide { max-width: none; flex: 1; }
  h3 { font-size: .7rem; text-transform: uppercase; letter-spacing: .08em; color: var(--muted); margin: 0 0 .3rem; }
  h3 small { color: var(--accent); }
  button { display: block; color: var(--link); text-align: left; padding: .05rem 0; }
  button small { color: var(--muted); }
  .h { color: var(--fg-dim); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; max-width: 100%; }
  .h:hover { color: var(--fg); }
  .empty { color: var(--muted); margin: 0; }
  button.here { color: var(--fg); font-weight: 600; }
  .thumbs { display: flex; flex-wrap: wrap; gap: .4rem; }
  .thumbs img { height: 64px; border-radius: 3px; border: 1px solid var(--border); }
  .thumbs span { display: inline-block; padding: .2rem .4rem; border: 1px solid var(--border); border-radius: 3px; color: var(--link); }
  .bad { color: var(--error); margin: 0; }
  .mentions { margin-bottom: .35rem; }
  .mention { display: flex; gap: .5rem; align-items: baseline; padding-left: .75rem; }
  .ctx { flex: 1; min-width: 0; color: var(--fg-dim); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  button.ctx:hover { color: var(--fg); }
  .ctx mark { background: var(--completion); color: var(--fg); }
  button.act { display: inline; color: var(--accent); font-size: .75rem; }
</style>
