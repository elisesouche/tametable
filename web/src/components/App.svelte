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

  const right = $derived(store.shown.graph || store.shown.map);
  const cols = $derived([store.shown.tree ? '15rem' : null, 'minmax(0, 1fr)', right ? 'minmax(0, 0.8fr)' : null].filter(Boolean).join(' '));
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
      <div class="panel editor" class:focused={f('editor')}>
        <RecordHeader />
        <Editor />
      </div>
      {#if store.shown.info}
        <div class="panel info" class:focused={f('info')}><Info /></div>
      {/if}
    </section>
    {#if right}
      <section class="right">
        {#if store.shown.graph}<div class="panel" class:focused={f('graph')}><Graph /></div>{/if}
        {#if store.shown.map}<div class="panel" class:focused={f('map')}><Map /></div>{/if}
      </section>
    {/if}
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
  .center, .right { display: flex; flex-direction: column; min-width: 0; min-height: 0; }
  .panel { position: relative; min-height: 0; border: 1px solid transparent; border-right-color: var(--border); }
  .panel.focused { border-color: var(--accent-dim); }
  .editor { flex: 1; display: flex; flex-direction: column; }
  .info { height: 11rem; border-top-color: var(--border); background: var(--bg-alt); }
  .right .panel { flex: 1; }
  .right .panel + .panel { border-top-color: var(--border); }
  aside { background: var(--bg-alt); overflow: hidden; }
  footer { height: 1.6rem; display: flex; gap: 1rem; align-items: center; padding: 0 .75rem; font-size: .75rem; background: var(--bg-alt); border-top: 1px solid var(--border); color: var(--muted); }
  .game { color: var(--accent); text-transform: capitalize; }
  .issues { color: var(--warn); }
  .hint { margin-left: auto; }
  .toast { position: fixed; bottom: 2.4rem; right: 1rem; background: var(--bg-alt); border: 1px solid var(--accent); padding: .4rem .8rem; border-radius: 4px; z-index: 60; font-size: .85rem; }
  .fatal { padding: 2rem; color: var(--error); }
</style>
