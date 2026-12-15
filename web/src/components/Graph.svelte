<script lang="ts">
  import { onMount, untrack } from 'svelte';
  import cytoscape from 'cytoscape';
  import elk from 'cytoscape-elk';
  import { cssVar } from '../lib/dom';
  import { store } from '../lib/store.svelte';
  import { connectScene, insertScene, linkScenes, newScene, setCondition, unlinkScenes } from '../lib/commands';

  cytoscape.use(elk);

  let host: HTMLDivElement;
  let cy: cytoscape.Core;
  let selected = $state<string | null>(null);
  /** Elements of the last layout: autosaves refresh the graph, relayout only on a real change. */
  let shape = '';
  /** A layout is scheduled or running: node positions are stale until it lands. */
  let laying = false;
  let timer: ReturnType<typeof setTimeout> | undefined;
  /** Node to bring into view once the pending layout lands. */
  let reveal: string | null = null;
  /** Last selected node that had a real position: it stays put on screen across relayouts. */
  let anchor: string | null = null;
  /** The link picked with a click; its toolbar floats at the arrow's middle (rendered coordinates). */
  let link = $state<{ from: string; to: string; x: number; y: number } | null>(null);

  /**
   * Relayout when the graph's shape changed. One edit can refresh the graph several
   * times in a row (creating a scene after another: create, `next`, `act`), so
   * relayouts are coalesced; only the very first one fits the view.
   */
  function render() {
    if (!cy) return;
    const els = elements();
    const next = JSON.stringify(els);
    if (next === shape) return;
    shape = next;
    clearTimeout(timer);
    if (cy.nodes().empty()) return layout(els);
    laying = true;
    timer = setTimeout(() => layout(els), 40);
  }

  function elements(): cytoscape.ElementDefinition[] {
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
    for (const e of g.edges) els.push({ data: { id: `${e.from}->${e.to}`, source: e.from, target: e.to, label: e.condition ?? '' }, classes: e.condition ? 'conditional' : '' });
    return els;
  }

  function layout(els: cytoscape.ElementDefinition[]) {
    laying = true;
    const first = cy.nodes().empty();
    // the anchor's screen position before the relayout, to pan it back there after
    const a = [selected, anchor].map((id) => (id ? cy.getElementById(id) : null)).find((n) => n?.nonempty());
    const before = a ? { ...a.renderedPosition() } : null;
    cy.stop(true);
    cy.elements().remove();
    cy.add(els);
    const l = cy.layout({
      name: 'elk',
      nodeDimensionsIncludeLabels: true,
      fit: first,
      padding: 16,
      elk: {
        algorithm: 'layered',
        'elk.direction': 'DOWN', // the story flows top to bottom
        'elk.hierarchyHandling': 'INCLUDE_CHILDREN',
        'elk.layered.spacing.nodeNodeBetweenLayers': 64, // room for the link labels
        'elk.spacing.nodeNode': 24,
      },
    } as cytoscape.LayoutOptions);
    l.one('layoutstop', () => {
      const n = a ? cy.getElementById(a.id()) : null;
      if (before && n?.nonempty()) {
        const p = n.renderedPosition();
        cy.panBy({ x: before.x - p.x, y: before.y - p.y });
      }
      laying = false;
      highlight();
      if (link) pickLink(linkEdge()); // the edge was re-created (or is gone)
      const id = reveal;
      reveal = null;
      if (id) show(id);
    });
    l.run();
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
    if (laying) reveal = id; // its position is not known yet
    else show(id);
  }

  /** Center on `id` if it is out of view. */
  function show(id: string) {
    const n = cy.getElementById(id);
    if (n.empty()) return;
    anchor = id;
    const bb = n.renderedBoundingBox();
    if (bb.x1 < 0 || bb.y1 < 0 || bb.x2 > cy.width() || bb.y2 > cy.height()) {
      cy.stop(true);
      cy.animate({ center: { eles: n }, duration: 150 });
    }
  }

  function pickLink(e: cytoscape.EdgeSingular | null) {
    cy.edges('.picked').removeClass('picked');
    if (!e?.nonempty() || e.hasClass('ghost')) return void (link = null);
    e.addClass('picked');
    const m = e.renderedMidpoint();
    link = { from: e.source().id(), to: e.target().id(), x: m.x, y: m.y };
  }

  const linkEdge = () => (link ? cy.getElementById(`${link.from}->${link.to}`) : null) as cytoscape.EdgeSingular | null;

  function unlink() {
    if (!link) return;
    const { from, to } = link;
    pickLink(null);
    void unlinkScenes(from, to);
  }

  function insert() {
    if (!link) return;
    const { from, to } = link;
    pickLink(null);
    void insertScene(from, to);
  }

  function condition() {
    if (!link) return;
    const { from, to } = link;
    pickLink(null);
    void setCondition(from, to);
  }

  function scenes() {
    return cy.nodes().not('.act, .ghost') as cytoscape.NodeCollection;
  }

  function onKey(e: KeyboardEvent) {
    if (e.ctrlKey || e.metaKey || e.altKey) return;
    if (link) {
      const act = { x: unlink, d: unlink, Delete: unlink, Backspace: unlink, i: insert, e: condition, Escape: () => pickLink(null) }[e.key];
      if (act) {
        e.preventDefault();
        return act();
      }
      pickLink(null);
    }
    const cur = selected ? cy.getElementById(selected) : null;
    // the flow runs downwards: j/k follow the links, h/l move along a row
    const byX = (c: cytoscape.NodeCollection) =>
      (c.toArray() as cytoscape.NodeSingular[]).sort((a, b) => a.position('x') - b.position('x'));
    const pick = (c: cytoscape.NodeCollection) => { const s = byX(c); if (s.length) select(s[0].id()); };
    switch (e.key) {
      case 'j': cur ? pick(cur.outgoers('node')) : pick(scenes().roots()); break;
      case 'k': if (cur) pick(cur.incomers('node')); break;
      case 'h':
      case 'l': {
        if (!cur) { pick(scenes()); break; }
        const y = cur.position('y');
        const row = byX(scenes().filter((n) => Math.abs((n as cytoscape.NodeSingular).position('y') - y) < 20));
        const i = row.findIndex((n) => n.id() === cur.id());
        const next = row[(i + (e.key === 'l' ? 1 : -1) + row.length) % row.length];
        if (next) select(next.id());
        break;
      }
      case 'Enter': case 'o': if (selected) store.open(selected); break;
      case 'f': cy.fit(undefined, 16); break;
      case 'a': newScene(selected ?? store.current); break;
      case 'c': connectScene(selected ?? store.current); break;
      default: return;
    }
    e.preventDefault();
  }

  const GHOST = 'ghost:target';
  const isScene = (n: cytoscape.NodeSingular) => !n.hasClass('act') && !n.hasClass('ghost');

  /**
   * Drag from a scene onto another to add a `next` link, or onto empty space
   * to create a scene after it (a dashed arrow follows the pointer).
   */
  function linkByDragging() {
    let from: string | null = null;
    let over: string | null = null;
    /** Where the drag started (rendered), and whether it went far enough to mean it. */
    let start = { x: 0, y: 0 };
    let far = false;
    const removeGhost = () => cy.remove(cy.getElementById(GHOST)); // and its edge
    const end = () => {
      cy.nodes('.target').removeClass('target');
      cy.userPanningEnabled(true);
      from = over = null;
      far = false;
    };
    cy.on('tapstart', 'node', (e) => {
      if (!isScene(e.target)) return;
      removeGhost(); // left over from a drop whose title prompt is still open
      from = e.target.id();
      start = { ...e.renderedPosition };
      cy.userPanningEnabled(false); // dragging on a node pans the view otherwise
    });
    cy.on('tapdrag', (e) => {
      if (!from) return;
      far ||= Math.hypot(e.renderedPosition.x - start.x, e.renderedPosition.y - start.y) > 20;
      const ghost = cy.getElementById(GHOST);
      if (ghost.nonempty()) return void ghost.position(e.position);
      cy.add([
        { group: 'nodes', data: { id: GHOST }, position: { ...e.position }, classes: 'ghost' },
        { group: 'edges', data: { id: `${GHOST}:edge`, source: from, target: GHOST, label: '' }, classes: 'ghost' },
      ]);
    });
    cy.on('tapdragover', 'node', (e) => {
      if (!from || !isScene(e.target) || e.target.id() === from) return;
      over = e.target.id();
      e.target.addClass('target');
    });
    cy.on('tapdragout', 'node', (e) => {
      if (e.target.id() === over) over = null;
      e.target.removeClass('target');
    });
    cy.on('tapend', (e) => {
      const [a, b, meant] = [from, over, far];
      end();
      if (!a) return;
      if (b) {
        removeGhost();
        return void linkScenes(a, b);
      }
      const bb = cy.getElementById(a).boundingBox();
      const p = e.position;
      const onSource = p.x >= bb.x1 && p.x <= bb.x2 && p.y >= bb.y1 && p.y <= bb.y2;
      if (!meant || onSource) return void removeGhost();
      // dropped on empty space (or an act's box): a new scene after `a`; the arrow stays while the title is asked
      void newScene(a).finally(removeGhost);
    });
  }

  onMount(() => {
    cy = cytoscape({
      container: host,
      wheelSensitivity: 0.3,
      boxSelectionEnabled: false,
      // positions come from the layout and are not kept: dragging a scene links it instead
      autoungrabify: true,
      style: [
        { selector: 'node', style: {
          label: 'data(label)', 'font-size': 11, color: cssVar('--fg'), 'text-wrap': 'wrap', 'text-max-width': '110px',
          'text-valign': 'center', 'text-halign': 'center', shape: 'round-rectangle', width: 120, height: 36,
          'background-color': cssVar('--node'), 'border-width': 1, 'border-color': cssVar('--border'),
        } },
        { selector: 'node.played', style: { 'background-color': cssVar('--node-played'), color: cssVar('--muted') } },
        { selector: 'node.act', style: {
          'background-opacity': 0.04, 'background-color': cssVar('--accent'), 'border-color': cssVar('--border'),
          'text-valign': 'top', 'text-halign': 'center', 'font-size': 12, color: cssVar('--muted'), padding: '14px',
        } },
        { selector: 'node.current', style: { 'border-color': cssVar('--accent'), 'border-width': 2.5 } },
        { selector: 'node.selected', style: { 'underlay-color': cssVar('--accent'), 'underlay-opacity': 0.25, 'underlay-padding': 5 } },
        { selector: 'edge', style: {
          width: 1.2, 'line-color': cssVar('--edge'), 'target-arrow-color': cssVar('--edge'), 'target-arrow-shape': 'triangle',
          'curve-style': 'bezier', label: 'data(label)', 'font-size': 9, color: cssVar('--muted'),
          'text-background-color': cssVar('--bg'), 'text-background-opacity': 1, 'text-background-padding': '2px',
        } },
        { selector: 'edge.conditional', style: { 'line-style': 'dashed' } },
        { selector: 'edge.hover', style: { 'line-color': cssVar('--accent-dim'), 'target-arrow-color': cssVar('--accent-dim'), width: 2 } },
        { selector: 'edge.picked', style: { 'line-color': cssVar('--accent'), 'target-arrow-color': cssVar('--accent'), width: 2.5 } },
        { selector: 'node.ghost', style: { width: 1, height: 1, opacity: 0, label: '', events: 'no' } },
        { selector: 'edge.ghost', style: {
          'line-style': 'dashed', 'line-color': cssVar('--accent'), 'target-arrow-color': cssVar('--accent'), events: 'no',
        } },
        { selector: 'node.target', style: { 'border-color': cssVar('--accent'), 'border-width': 2.5, 'underlay-color': cssVar('--accent'), 'underlay-opacity': 0.25, 'underlay-padding': 5 } },
      ],
    });
    // cytoscape's mousedown blurs the focused element (and cancels the default focus):
    // take focus after it, or the panel keys go nowhere (or to the editor)
    cy.on('tapstart', () => host.focus());
    // click an arrow to pick it (toolbar: insert a scene, unlink); click elsewhere to drop it
    cy.on('tap', 'edge', (e) => pickLink(e.target));
    cy.on('tap', (e) => { if (e.target === cy) pickLink(null); });
    cy.on('viewport', () => { if (link) pickLink(linkEdge()); });
    cy.on('mouseover', 'edge', (e) => { e.target.addClass('hover'); host.style.cursor = 'pointer'; });
    cy.on('mouseout', 'edge', (e) => { e.target.removeClass('hover'); host.style.cursor = ''; });
    cy.on('tap', 'node', (e) => {
      pickLink(null);
      const n = e.target as cytoscape.NodeSingular;
      if (n.hasClass('act')) return;
      select(n.id());
      store.open(n.id());
    });
    linkByDragging();
    store.focusers.scenes = () => host.focus();
    // laid out while hidden (0×0): fit once the tab shows
    let wasHidden = host.clientWidth === 0;
    const ro = new ResizeObserver(() => {
      cy.resize();
      if (wasHidden && host.clientWidth > 0) cy.fit(undefined, 16);
      wasHidden = host.clientWidth === 0;
    });
    ro.observe(host);
    render();
    return () => { clearTimeout(timer); ro.disconnect(); cy.destroy(); };
  });

  // only the graph is tracked: render() reads the current record and selection
  // too, and navigating must not relayout (it jumped the view on every click)
  $effect(() => { void store.graph; untrack(render); });
  // select the record opened elsewhere, once (when it changes, or when its scene
  // first shows up). Untracked: select() reads the selection, and re-running on
  // it snapped hjkl back to the open scene; a graph refresh must not reset it either
  let followed: string | null = null;
  $effect(() => {
    const id = store.current;
    const inGraph = !!id && store.graph.nodes.some((n) => n.id === id);
    untrack(() => {
      if (inGraph && id !== followed) select(id);
      else highlight();
      followed = inGraph ? id : null;
    });
  });
</script>

<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<div class="graph" tabindex="-1" bind:this={host} onkeydown={onKey} onfocus={() => (store.focused = 'scenes')} role="application" aria-label="Scene graph"></div>
{#if link}
  <!-- mousedown is cancelled so that keyboard focus stays on the graph -->
  <div class="linkbar" style:left="{link.x}px" style:top="{link.y}px" role="toolbar" tabindex="-1" onmousedown={(e) => e.preventDefault()}>
    <button onclick={insert} title="Insert a new scene on this link (i)">+ scene</button>
    <button onclick={condition} title="Set the condition of this link (e)">if…</button>
    <button onclick={unlink} title="Delete this link (x)">× unlink</button>
  </div>
{/if}
{#if !store.graph.nodes.length}<p class="empty">No scenes yet. Create one with <kbd>a</kbd> here or <kbd>SPC n s</kbd>.</p>{/if}
<p class="keys"><kbd>a</kbd> new scene after selected · <kbd>c</kbd> or drag: link to a scene (drop on nothing: new scene) · <kbd>j k</kbd> follow links · <kbd>h l</kbd> along a row · <kbd>Enter</kbd> open · <kbd>f</kbd> fit · click a link: <kbd>i</kbd> insert scene, <kbd>e</kbd> condition, <kbd>x</kbd> unlink</p>

<style>
  .graph { width: 100%; height: 100%; outline: none; }
  .empty { position: absolute; inset: 40% 0 auto; text-align: center; color: var(--muted); }
  .linkbar {
    position: absolute; transform: translate(-50%, calc(-100% - 8px)); display: flex; gap: 2px; padding: 2px;
    background: var(--bg); border: 1px solid var(--accent); font-size: .75rem; white-space: nowrap;
  }
  .linkbar button { padding: 1px 6px; }
  .linkbar button:hover { background: var(--bg-hover); }
  .keys { position: absolute; left: .6rem; bottom: .3rem; margin: 0; font-size: .7rem; color: var(--muted); pointer-events: none; }
</style>
