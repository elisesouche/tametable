<script lang="ts">
  import { api, fileUrl } from '../lib/api';
  import { isImage } from '../lib/links';
  import { store } from '../lib/store.svelte';
  import type { Summary } from '../lib/types';

  let el: HTMLDivElement;
  let backlinks = $state<Summary[]>([]);
  const rec = $derived(store.currentRecord);
  const issues = $derived(
    store.issues.filter((i) => (i.type === 'broken-link' && i.from === rec?.id) || ('id' in i && i.id === rec?.id)),
  );

  $effect(() => {
    const id = rec?.id;
    const _ = store.records; // refresh with the vault
    if (!id) return;
    api.backlinks(id).then((b) => {
      if (store.currentRecord?.id === id) backlinks = b;
    }).catch(() => (backlinks = []));
  });

  $effect(() => {
    store.focusers.backlinks = () => el?.focus();
  });
</script>

<div class="info" tabindex="-1" bind:this={el} onfocus={() => (store.focused = 'backlinks')}>
  {#if rec}
    <section>
      <h3>Backlinks <small>{backlinks.length}</small></h3>
      {#each backlinks as b}
        <button onclick={() => store.open(b.id)}>{b.title} <small>{store.kindLabel(b.kind)}</small></button>
      {:else}<p class="empty">None</p>{/each}
    </section>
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
          <div class="h" style:padding-left="{(h.level - 1) * .75}rem">{h.text}</div>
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
  .h { color: var(--fg-dim); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .empty { color: var(--muted); margin: 0; }
  .thumbs { display: flex; flex-wrap: wrap; gap: .4rem; }
  .thumbs img { height: 64px; border-radius: 3px; border: 1px solid var(--border); }
  .thumbs span { display: inline-block; padding: .2rem .4rem; border: 1px solid var(--border); border-radius: 3px; color: var(--link); }
  .bad { color: var(--error); margin: 0; }
</style>
