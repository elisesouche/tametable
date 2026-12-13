<script lang="ts">
  import { onMount } from 'svelte';
  import { installKeys, showIssues } from '../lib/commands';
  import { store, type Panel } from '../lib/store.svelte';
  import Editor from './Editor.svelte';
  import Graph from './Graph.svelte';
  import Info from './Info.svelte';
  import Map from './Map.svelte';
  import Palette from './Palette.svelte';
  import RecordHeader from './RecordHeader.svelte';
  import Tree from './Tree.svelte';
  import WhichKey from './WhichKey.svelte';

  let error = $state<string | null>(null);

  onMount(() => {
    installKeys();
    store.init().catch((e) => (error = `Cannot reach the Tametable server: ${e.message}`));
  });

  const cols = $derived(store.shown.tree ? '15rem minmax(0, 1fr)' : 'minmax(0, 1fr)');
  const tabs = [
    { id: 'editor', label: 'Editor' },
    { id: 'info', label: 'Info' },
    { id: 'graph', label: 'Graph' },
    { id: 'map', label: 'Map' },
  ] as const;
  const f = (p: Panel) => store.focused === p;
</script>

{#if error}
  <div class="fatal">{error}</div>
{:else}
  <main style:grid-template-columns={cols}>
    {#if store.shown.tree}
      <aside class="panel" class:focused={f('tree')}><Tree /></aside>
    {/if}
    <section class="center">
      <nav class="tabs">
        {#each tabs as t (t.id)}
          <button class:active={store.tab === t.id} onclick={() => store.focus(t.id)}>{t.label}</button>
        {/each}
      </nav>
      <div class="panel editor" class:focused={f('editor')} class:hidden={store.tab !== 'editor'}>
        <RecordHeader />
        <Editor />
      </div>
      <div class="panel info" class:focused={f('info')} class:hidden={store.tab !== 'info'}><Info /></div>
      <div class="panel" class:focused={f('graph')} class:hidden={store.tab !== 'graph'}><Graph /></div>
      <div class="panel" class:focused={f('map')} class:hidden={store.tab !== 'map'}><Map /></div>
    </section>
  </main>
  <footer>
    <span class="game">{store.config?.game ?? ''}</span>
    <span>{store.records.length} records</span>
    {#if store.issues.length}<button class="issues" onclick={showIssues}>{store.issues.length} issue(s)</button>{/if}
    <span class="hint"><kbd>SPC</kbd> commands · <kbd>SPC SPC</kbd> find · <kbd>gd</kbd> follow · <kbd>C-o</kbd> back</span>
  </footer>
  <Palette />
  <WhichKey />
  {#if store.toast}<div class="toast">{store.toast}</div>{/if}
{/if}

<style>
  main { display: grid; height: calc(100vh - 1.6rem); }
  .center { display: flex; flex-direction: column; min-width: 0; min-height: 0; }
  .tabs { display: flex; background: var(--bg-alt); border-bottom: 1px solid var(--border); }
  .tabs button { padding: .3rem .9rem; font-size: .8rem; color: var(--muted); border-bottom: 2px solid transparent; }
  .tabs button.active { color: var(--accent); border-bottom-color: var(--accent); }
  .panel { position: relative; min-height: 0; flex: 1; border: 1px solid transparent; border-right-color: var(--border); }
  .panel.focused { border-color: var(--accent-dim); }
  .panel.hidden { display: none; }
  .editor { display: flex; flex-direction: column; }
  .info { background: var(--bg-alt); }
  aside { background: var(--bg-alt); overflow: hidden; }
  footer { height: 1.6rem; display: flex; gap: 1rem; align-items: center; padding: 0 .75rem; font-size: .75rem; background: var(--bg-alt); border-top: 1px solid var(--border); color: var(--muted); }
  .game { color: var(--accent); text-transform: capitalize; }
  .issues { color: var(--warn); }
  .hint { margin-left: auto; }
  .toast { position: fixed; bottom: 2.4rem; right: 1rem; background: var(--bg-alt); border: 1px solid var(--accent); padding: .4rem .8rem; border-radius: 4px; z-index: 60; font-size: .85rem; }
  .fatal { padding: 2rem; color: var(--error); }
</style>
