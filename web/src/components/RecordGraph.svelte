<script lang="ts">
  // Obsidian-style graph of records and the links between them (body links and
  // refs, plus dashed parent → sub-note edges). `local` shows only the current
  // record's neighbourhood, `depth` hops away.
  import { onMount, untrack } from 'svelte';
  import cytoscape from 'cytoscape';
  import { cssVar } from '../lib/dom';
  import { store } from '../lib/store.svelte';
  import { kindColor as color } from '../lib/kinds';

  let { local = false }: { local?: boolean } = $props();

  let host: HTMLDivElement;
  let cy: cytoscape.Core;
  let depth = $state(1);
  let selected: string | null = null;
  /** Node and edge set of the last layout: relayout only when it changes. */
  let shape = '';
  /** A layout was asked for while hidden (0×0), where cose/concentric collapse. */
  let pending = false;


  interface Edge { from: string; to: string; parent?: boolean }

  const allEdges = $derived.by((): Edge[] => [
    ...store.links,
    ...store.records.filter((r) => r.parent).map((r) => ({ from: r.parent!, to: r.id, parent: true })),
  ]);

  /** Hop distance from the current record, for the ids in the local graph. */
  function neighbourhood(): Map<string, number> {
    const hops = new Map<string, number>();
    if (!store.current || !store.byId.has(store.current)) return hops;
    hops.set(store.current, 0);
    let frontier = new Set([store.current]);
    for (let d = 1; d <= depth && frontier.size; d++) {
      const next = new Set<string>();
      for (const e of allEdges) {
        for (const [a, b] of [[e.from, e.to], [e.to, e.from]]) {
          if (frontier.has(a) && !hops.has(b) && store.byId.has(b)) {
            hops.set(b, d);
            next.add(b);
          }
        }
      }
      frontier = next;
    }
    return hops;
  }

  function elements(): cytoscape.ElementDefinition[] {
    const hops = local ? neighbourhood() : null;
    const keep = (id: string) => (hops ? hops.has(id) : store.byId.has(id));
    const edges = allEdges.filter((e) => keep(e.from) && keep(e.to));
    const degree = new Map<string, number>();
    for (const e of edges) for (const id of [e.from, e.to]) degree.set(id, (degree.get(id) ?? 0) + 1);
    const nodes = store.records.filter((r) => keep(r.id));
    return [
      ...nodes.map((r) => ({
        data: {
          id: r.id,
          label: r.title,
          color: color(r.kind),
          size: Math.min(34, 9 + 3 * Math.sqrt(degree.get(r.id) ?? 0)),
          hop: hops?.get(r.id) ?? 0,
        },
      })),
      ...edges.map((e) => ({
        data: { id: `${e.from}->${e.to}`, source: e.from, target: e.to },
        classes: e.parent ? 'parent' : '',
      })),
    ];
  }

  function render() {
    if (!cy) return;
    const els = elements();
    const next = els.map((e) => e.data.id).join('|') + (local ? `@${store.current}:${depth}` : '');
    if (next === shape && !pending) {
      // same graph: titles may have changed
      for (const e of els) if (!e.data.source) cy.getElementById(e.data.id!).data('label', e.data.label);
      return highlight();
    }
    if (host.clientWidth === 0) {
      pending = true;
      return;
    }
    pending = false;
    shape = next;
    cy.elements().remove();
    cy.add(els);
    const layout = local
      ? { name: 'concentric', concentric: (n: cytoscape.NodeSingular) => depth + 1 - n.data('hop'), levelWidth: () => 1, minNodeSpacing: 48, animate: false, padding: 24 }
      : { name: 'cose', animate: false, padding: 24, nodeRepulsion: () => 60000, idealEdgeLength: () => 120, edgeElasticity: () => 60, gravity: 0.2, nodeOverlap: 20, numIter: 2500, componentSpacing: 80 };
    cy.layout(layout as cytoscape.LayoutOptions).run();
    highlight();
  }

  function highlight() {
    if (!cy) return;
    cy.elements().removeClass('current near selected');
    if (selected && !cy.getElementById(selected).length) selected = null;
    const cur = store.current ? cy.getElementById(store.current) : null;
    if (cur?.length) {
      cur.addClass('current');
      cur.connectedEdges().addClass('near');
    }
    if (selected) cy.getElementById(selected).addClass('selected');
  }

  function reveal(n: cytoscape.CollectionReturnValue) {
    const bb = n.renderedBoundingBox();
    if (bb.x1 < 0 || bb.y1 < 0 || bb.x2 > cy.width() || bb.y2 > cy.height()) cy.animate({ center: { eles: n }, duration: 150 });
  }

  /** n/p walk the current record's neighbours. */
  function cycle(step: number) {
    const cur = store.current ? cy.getElementById(store.current) : null;
    if (!cur?.length) return;
    const ns = (cur.neighborhood('node').toArray() as cytoscape.NodeSingular[])
      .sort((a, b) => String(a.data('label')).localeCompare(String(b.data('label')), 'fr'));
    if (!ns.length) return;
    const i = ns.findIndex((n) => n.id() === selected);
    selected = ns[(i + step + ns.length) % ns.length].id();
    highlight();
    reveal(cy.getElementById(selected));
  }

  function onKey(e: KeyboardEvent) {
    if (e.ctrlKey || e.metaKey || e.altKey) return;
    switch (e.key) {
      case 'n': case 'j': cycle(1); break;
      case 'p': case 'k': cycle(-1); break;
      case 'Enter': case 'o': if (selected) store.open(selected); break;
      case 'f': cy.fit(undefined, 24); break;
      case 'c': if (store.current && cy.getElementById(store.current).length) cy.animate({ center: { eles: cy.getElementById(store.current) }, duration: 150 }); break;
      case '+': case '=': if (local && depth < 3) depth++; break;
      case '-': if (local && depth > 1) depth--; break;
      default: return;
    }
    e.preventDefault();
  }

  onMount(() => {
    const panel = local ? 'local' : 'graph';
    cy = cytoscape({
      container: host,
      wheelSensitivity: 0.3,
      boxSelectionEnabled: false,
      minZoom: 0.1,
      maxZoom: 4,
      style: [
        { selector: 'node', style: {
          width: 'data(size)', height: 'data(size)', 'background-color': 'data(color)',
          label: 'data(label)', 'font-size': 10, color: cssVar('--fg-dim'), 'text-valign': 'bottom', 'text-margin-y': 3,
          'text-wrap': 'ellipsis', 'text-max-width': '120px', 'min-zoomed-font-size': 7, 'text-opacity': 0.85,
        } },
        { selector: 'node.current', style: { 'border-width': 3, 'border-color': cssVar('--fg'), color: cssVar('--fg'), 'font-size': 12 } },
        { selector: 'node.selected', style: { 'underlay-color': cssVar('--accent'), 'underlay-opacity': 0.35, 'underlay-padding': 6 } },
        { selector: 'edge', style: {
          width: 1, 'line-color': cssVar('--edge'), 'line-opacity': 0.6, 'curve-style': 'bezier',
          'target-arrow-shape': 'triangle', 'target-arrow-color': cssVar('--edge'), 'arrow-scale': 0.6,
        } },
        { selector: 'edge.parent', style: { 'line-style': 'dashed', 'target-arrow-shape': 'none' } },
        { selector: 'edge.near', style: { 'line-color': cssVar('--accent'), 'target-arrow-color': cssVar('--accent'), 'line-opacity': 1, width: 1.6 } },
      ],
    });
    // cytoscape's mousedown blurs the focused element (and cancels the default focus):
    // take focus after it, or the panel keys go nowhere (or to the editor)
    cy.on('tapstart', () => host.focus());
    cy.on('tap', 'node', (e) => {
      selected = (e.target as cytoscape.NodeSingular).id();
      store.open(selected);
    });
    store.focusers[panel] = () => host.focus();
    const ro = new ResizeObserver(() => {
      cy.resize();
      if (pending && host.clientWidth > 0) render();
    });
    ro.observe(host);
    render();
    return () => { ro.disconnect(); cy.destroy(); };
  });

  $effect(() => {
    // re-run on vault changes, on navigation (local), and on depth
    void [store.records, store.links, depth];
    if (local) void store.current;
    untrack(render);
  });

  $effect(() => {
    const id = store.current;
    if (local || !cy) return highlight();
    highlight();
    const n = id ? cy.getElementById(id) : null;
    if (n?.length) reveal(n);
  });

  const kinds = $derived([...new Set(store.records.map((r) => r.kind))]);
</script>

<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<div class="graph" tabindex="-1" bind:this={host} onkeydown={onKey}
  onfocus={() => (store.focused = local ? 'local' : 'graph')} role="application" aria-label={local ? 'Local graph' : 'Record graph'}></div>
{#if local}
  <div class="overlay">depth {depth} <kbd>+</kbd><kbd>-</kbd></div>
  {#if !store.current}<p class="empty">No record open.</p>{:else if store.bookDoc}<p class="empty">A book section has no links to graph. Records that cite it are listed under Backlinks.</p>{/if}
{:else}
  <div class="overlay legend">
    {#each kinds as k}<span><i style:background={color(k)}></i>{store.kindLabel(k)}</span>{/each}
  </div>
{/if}

<style>
  .graph { width: 100%; height: 100%; outline: none; }
  .overlay { position: absolute; left: .5rem; bottom: .4rem; font-size: .7rem; color: var(--muted); pointer-events: none; }
  .overlay kbd { margin-left: .3rem; }
  .legend { display: flex; flex-wrap: wrap; gap: .2rem .7rem; right: .5rem; }
  .legend i { display: inline-block; width: .55rem; height: .55rem; border-radius: 50%; margin-right: .25rem; }
  .empty { position: absolute; inset: 40% 0 auto; text-align: center; color: var(--muted); }
</style>
