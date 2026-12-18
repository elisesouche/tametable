<script lang="ts">
  import { onMount } from 'svelte';
  import { installKeys, switchVault } from '../lib/commands';
  import { showIssues } from '../lib/records';
  import { SIDES, store, type Panel } from '../lib/store.svelte';
  import BookHeader from './BookHeader.svelte';
  import Editor from './Editor.svelte';
  import Graph from './Graph.svelte';
  import Info from './Info.svelte';
  import Library from './Library.svelte';
  import Map from './Map.svelte';
  import Palette from './Palette.svelte';
  import RecordGraph from './RecordGraph.svelte';
  import RecordHeader from './RecordHeader.svelte';
  import Tree from './Tree.svelte';
  import WhichKey from './WhichKey.svelte';

  let error = $state<string | null>(null);
  let main = $state<HTMLElement>();
  let right = $state<HTMLElement>();

  onMount(() => {
    installKeys();
    store
      .init()
      .then(() => {
        if (store.noVault) return switchVault();
      })
      .catch((e) => (error = `Cannot reach the Tametable server: ${e.message}`));
  });

  $effect(() => {
    JSON.stringify(store.layout); // track every field
    store.saveLayout();
  });

  const L = $derived(store.layout);
  const cols = $derived(L.left ? `minmax(0, ${L.splitX}fr) 5px minmax(0, ${1 - L.splitX}fr)` : 'minmax(0, 1fr)');
  const rows = $derived(L.side ? `minmax(0, ${L.splitY}fr) 5px minmax(0, ${1 - L.splitY}fr)` : 'minmax(0, 1fr)');
  const f = (p: Panel) => store.focused === p;

  /** Drag a divider: `axis` x moves the left pane's edge, y the editor's bottom. */
  function drag(axis: 'x' | 'y', e: PointerEvent) {
    const box = (axis === 'x' ? main : right)!.getBoundingClientRect();
    const el = e.currentTarget as HTMLElement;
    el.setPointerCapture(e.pointerId);
    const move = (ev: PointerEvent) => {
      const t = axis === 'x' ? (ev.clientX - box.left) / box.width : (ev.clientY - box.top) / box.height;
      const v = Math.min(0.85, Math.max(0.15, t));
      if (axis === 'x') store.layout.splitX = v;
      else store.layout.splitY = v;
    };
    const up = () => {
      el.removeEventListener('pointermove', move);
      el.removeEventListener('pointerup', up);
    };
    el.addEventListener('pointermove', move);
    el.addEventListener('pointerup', up);
  }
</script>

{#if error}
  <div class="fatal">{error}</div>
{:else if store.noVault}
  <div class="welcome">
    <h1>Tametable</h1>
    <p>No vault is open. Pick a recent one, open a folder, or create a new vault.</p>
    <p><kbd>SPC v v</kbd> opens the vault finder again.</p>
  </div>
  <Palette />
  <WhichKey />
{:else}
  <main bind:this={main} style:grid-template-columns={cols}>
    <section class="left" class:hidden={!L.left}>
      <nav class="tabs">
        {#each store.tabs as t (t.id)}
          <button class:active={L.tab === t.id} onclick={() => store.focus(t.id)}>{t.label}</button>
        {/each}
      </nav>
      <div class="panel tree" class:focused={f('tree')} class:hidden={L.tab !== 'tree'}><Tree /></div>
      <div class="panel" class:focused={f('scenes')} class:hidden={L.tab !== 'scenes'}><Graph /></div>
      <div class="panel" class:focused={f('graph')} class:hidden={L.tab !== 'graph'}><RecordGraph /></div>
      <div class="panel" class:focused={f('map')} class:hidden={L.tab !== 'map'}><Map /></div>
      {#if store.library}
        <div class="panel" class:focused={f('library')} class:hidden={L.tab !== 'library'}><Library /></div>
      {/if}
    </section>
    {#if L.left}
      <!-- svelte-ignore a11y_no_static_element_interactions -->
      <div class="gutter x" onpointerdown={(e) => drag('x', e)}></div>
    {/if}
    <section class="right" bind:this={right} style:grid-template-rows={rows}>
      <div class="panel editor" class:focused={f('editor')}>
        {#if store.bookDoc}<BookHeader />{:else}<RecordHeader />{/if}
        <Editor />
      </div>
      {#if L.side}
        <!-- svelte-ignore a11y_no_static_element_interactions -->
        <div class="gutter y" onpointerdown={(e) => drag('y', e)}></div>
      {/if}
      <div class="side" class:hidden={!L.side}>
        <nav class="tabs">
          {#each SIDES as s (s.id)}
            <button class:active={L.side === s.id} onclick={() => store.focus(s.id)}>{s.label}</button>
          {/each}
          <button class="close" title="Hide (SPC t b / SPC t l)" onclick={() => (store.layout.side = null)}>×</button>
        </nav>
        <div class="panel" class:focused={f('backlinks')} class:hidden={L.side !== 'backlinks'}><Info /></div>
        <div class="panel" class:focused={f('local')} class:hidden={L.side !== 'local'}><RecordGraph local /></div>
      </div>
    </section>
  </main>
  <footer>
    <span class="game">{store.config?.game ?? ''}</span>
    <span>{store.records.length} records</span>
    {#if store.issues.length}<button class="issues" onclick={showIssues}>{store.issues.length} issue(s)</button>{/if}
    {#if !store.online}<span class="offline" title="Reconnecting to the Tametable server: changes on disk will show up once it is back">offline</span>{/if}
    <span class="hint"><kbd>SPC</kbd> commands · <kbd>SPC SPC</kbd> find · <kbd>gd</kbd> follow · <kbd>C-o</kbd> <kbd>C-i</kbd> back/forward · <kbd>SPC [ ]</kbd> tabs</span>
  </footer>
  <Palette />
  <WhichKey />
  {#if store.toast}<div class="toast">{store.toast}</div>{/if}
{/if}

<style>
  main { display: grid; height: calc(100vh - 1.6rem); }
  .left, .side { display: flex; flex-direction: column; min-width: 0; min-height: 0; }
  .left { background: var(--bg-alt); }
  .right { display: grid; min-width: 0; min-height: 0; }
  .tabs { display: flex; background: var(--bg-alt); border-bottom: 1px solid var(--border); }
  .tabs button { padding: .3rem .9rem; font-size: .8rem; color: var(--muted); border-bottom: 2px solid transparent; }
  .tabs button.active { color: var(--accent); border-bottom-color: var(--accent); }
  .tabs .close { margin-left: auto; padding: .3rem .7rem; }
  .tabs .close:hover { color: var(--fg); }
  .panel { position: relative; min-width: 0; min-height: 0; flex: 1; border: 1px solid transparent; }
  .panel.focused { border-color: var(--accent-dim); }
  .hidden { display: none !important; }
  .editor { display: flex; flex-direction: column; background: var(--bg); }
  .side .panel { background: var(--bg-alt); }
  .gutter { background: var(--border); }
  .gutter:hover, .gutter:active { background: var(--accent-dim); }
  .gutter.x { cursor: col-resize; }
  .gutter.y { cursor: row-resize; }
  footer { height: 1.6rem; display: flex; gap: 1rem; align-items: center; padding: 0 .75rem; font-size: .75rem; background: var(--bg-alt); border-top: 1px solid var(--border); color: var(--muted); }
  .game { color: var(--accent); text-transform: capitalize; }
  .issues { color: var(--warn); }
  .offline { color: var(--error); }
  .hint { margin-left: auto; }
  .toast { position: fixed; bottom: 2.4rem; right: 1rem; background: var(--bg-alt); border: 1px solid var(--accent); padding: .4rem .8rem; border-radius: 4px; z-index: 60; font-size: .85rem; }
  .welcome { max-width: 34rem; margin: 0 auto; padding: 14vh 1.5rem; }
  .welcome h1 { font-size: 1.6rem; margin: 0 0 .5rem; }
  .welcome p { color: var(--fg-dim); line-height: 1.5; }
  .fatal { padding: 2rem; color: var(--error); }
</style>
