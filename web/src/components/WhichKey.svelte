<script lang="ts">
  import { continuations } from '../lib/commands';
  import { store } from '../lib/store.svelte';
  const seq = $derived(store.leader);
  const items = $derived(seq ? continuations(seq) : []);
</script>

{#if seq}
  <div class="wk">
    <div class="seq">SPC {seq.join(' ')} <small>ESC cancels · DEL goes back</small></div>
    <div class="grid">
      {#each items as it}
        <span><kbd>{it.key}</kbd> <span class:prefix={it.label.startsWith('+')}>{it.label}</span></span>
      {/each}
    </div>
  </div>
{/if}

<style>
  .wk { position: fixed; left: 0; right: 0; bottom: 0; background: var(--bg-alt); border-top: 1px solid var(--accent); padding: .5rem 1rem .7rem; z-index: 40; font-size: .85rem; }
  .seq { color: var(--accent); margin-bottom: .35rem; font-family: var(--font-mono); }
  .seq small { color: var(--muted); margin-left: .5rem; }
  .grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(14rem, 1fr)); gap: .2rem 1rem; }
  kbd { color: var(--h2); font-family: var(--font-mono); }
  .prefix { color: var(--link); }
</style>
