<script lang="ts">
  import { onMount } from 'svelte';
  import cytoscape from 'cytoscape';
  import elk from 'cytoscape-elk';
  import { store } from '../lib/store.svelte';

  cytoscape.use(elk);

  let host: HTMLDivElement;
  let cy: cytoscape.Core;
  let selected = $state<string | null>(null);

  const css = (v: string) => getComputedStyle(document.documentElement).getPropertyValue(v).trim();

  function render() {
    if (!cy) return;
    const g = store.graph;
    const acts = [...new Set(g.nodes.map((n) => (n.act == null ? null : String(n.act))))];
    const els: cytoscape.ElementDefinition[] = [];
    for (const a of acts) if (a !== null) els.push({ data: { id: `act:${a}`, label: `Acte ${a}` }, classes: 'act' });
    for (const n of g.nodes) {
      els.push({
        data: { id: n.id, label: n.title, parent: n.act == null ? undefined : `act:${n.act}` },
        classes: n.status ?? 'planned',
      });
    }
    for (const e of g.edges) els.push({ data: { id: `${e.from}->${e.to}`, source: e.from, target: e.to, label: e.label ?? '' } });
    cy.elements().remove();
    cy.add(els);
    cy.layout({
      name: 'elk',
      nodeDimensionsIncludeLabels: true,
      fit: true,
      padding: 16,
      elk: {
        algorithm: 'layered',
        'elk.direction': 'RIGHT',
        'elk.hierarchyHandling': 'INCLUDE_CHILDREN',
        'elk.layered.spacing.nodeNodeBetweenLayers': 40,
        'elk.spacing.nodeNode': 14,
      },
    } as cytoscape.LayoutOptions).run();
    highlight();
  }

  function highlight() {
    if (!cy) return;
    cy.nodes().removeClass('current selected');
    if (store.current) cy.getElementById(store.current).addClass('current');
    if (selected) cy.getElementById(selected).addClass('selected');
  }

  function select(id: string | null) {
    if (!id) return;
    selected = id;
    highlight();
    const n = cy.getElementById(id);
    const bb = n.renderedBoundingBox();
    if (bb.x1 < 0 || bb.y1 < 0 || bb.x2 > cy.width() || bb.y2 > cy.height()) cy.animate({ center: { eles: n }, duration: 150 });
  }

  function scenes() {
    return cy.nodes().not('.act') as cytoscape.NodeCollection;
  }

  function onKey(e: KeyboardEvent) {
    if (e.ctrlKey || e.metaKey || e.altKey) return;
    const cur = selected ? cy.getElementById(selected) : null;
    const byY = (c: cytoscape.NodeCollection) =>
      (c.toArray() as cytoscape.NodeSingular[]).sort((a, b) => a.position('y') - b.position('y'));
    const pick = (c: cytoscape.NodeCollection) => { const s = byY(c); if (s.length) select(s[0].id()); };
    switch (e.key) {
      case 'l': cur ? pick(cur.outgoers('node')) : pick(scenes().roots()); break;
      case 'h': if (cur) pick(cur.incomers('node')); break;
      case 'j':
      case 'k': {
        if (!cur) { pick(scenes()); break; }
        const x = cur.position('x');
        const col = byY(scenes().filter((n) => Math.abs((n as cytoscape.NodeSingular).position('x') - x) < 30));
        const i = col.findIndex((n) => n.id() === cur.id());
        const next = col[(i + (e.key === 'j' ? 1 : -1) + col.length) % col.length];
        if (next) select(next.id());
        break;
      }
      case 'Enter': case 'o': if (selected) store.open(selected); break;
      case 'f': cy.fit(undefined, 16); break;
      default: return;
    }
    e.preventDefault();
  }

  onMount(() => {
    cy = cytoscape({
      container: host,
      wheelSensitivity: 0.3,
      boxSelectionEnabled: false,
      style: [
        { selector: 'node', style: {
          label: 'data(label)', 'font-size': 11, color: css('--fg'), 'text-wrap': 'wrap', 'text-max-width': '110px',
          'text-valign': 'center', 'text-halign': 'center', shape: 'round-rectangle', width: 120, height: 36,
          'background-color': css('--node'), 'border-width': 1, 'border-color': css('--border'),
        } },
        { selector: 'node.played', style: { 'background-color': css('--node-played'), color: css('--muted') } },
        { selector: 'node.act', style: {
          'background-opacity': 0.04, 'background-color': css('--accent'), 'border-color': css('--border'),
          'text-valign': 'top', 'text-halign': 'center', 'font-size': 12, color: css('--muted'), padding: '14px',
        } },
        { selector: 'node.current', style: { 'border-color': css('--accent'), 'border-width': 2.5 } },
        { selector: 'node.selected', style: { 'underlay-color': css('--accent'), 'underlay-opacity': 0.25, 'underlay-padding': 5 } },
        { selector: 'edge', style: {
          width: 1.2, 'line-color': css('--edge'), 'target-arrow-color': css('--edge'), 'target-arrow-shape': 'triangle',
          'curve-style': 'bezier', label: 'data(label)', 'font-size': 9, color: css('--muted'),
          'text-background-color': css('--bg'), 'text-background-opacity': 1, 'text-background-padding': '2px',
        } },
      ],
    });
    cy.on('tap', 'node', (e) => {
      const n = e.target as cytoscape.NodeSingular;
      if (n.hasClass('act')) return;
      select(n.id());
      store.open(n.id());
    });
    store.focusers.graph = () => host.focus();
    const ro = new ResizeObserver(() => cy.resize());
    ro.observe(host);
    render();
    return () => { ro.disconnect(); cy.destroy(); };
  });

  $effect(() => { store.graph; render(); });
  $effect(() => {
    const id = store.current;
    if (id && store.graph.nodes.some((n) => n.id === id)) select(id);
    else highlight();
  });
</script>

<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<div class="graph" tabindex="-1" bind:this={host} onkeydown={onKey} onfocus={() => (store.focused = 'graph')} role="application" aria-label="Scene graph"></div>
{#if !store.graph.nodes.length}<p class="empty">No scenes yet. Create one with <kbd>SPC n n</kbd>.</p>{/if}

<style>
  .graph { width: 100%; height: 100%; outline: none; }
  .empty { position: absolute; inset: 40% 0 auto; text-align: center; color: var(--muted); }
</style>
