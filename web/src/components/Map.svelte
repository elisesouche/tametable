<script lang="ts">
  import { onMount, untrack } from 'svelte';
  import * as maplibregl from 'maplibre-gl';
  import 'maplibre-gl/dist/maplibre-gl.css';
  import workerUrl from 'maplibre-gl/dist/maplibre-gl-worker.mjs?url';
  import { api } from '../lib/api';
  import { escapeHtml as esc } from '../lib/dom';
  import { streetViewUrl } from '../lib/links';
  import { kindColor } from '../lib/kinds';
  import { store } from '../lib/store.svelte';
  import type { PlaceFeature } from '../lib/types';

  /** From this zoom on, every pin shows its name. */
  const LABEL_ZOOM = 12;

  let host: HTMLDivElement;
  let map: maplibregl.Map;
  let markers = new Map<string, maplibregl.Marker>();
  /** Kind each marker was coloured for: a kind change recreates the marker. */
  let markerKinds = new Map<string, string>();
  let hover: maplibregl.Popup;
  let showLabels = $state(false);
  let dragHandlers = new Map<string, () => void>();
  let cursor = 0;

  function popupHtml(f: PlaceFeature) {
    const p = f.properties;
    const [lon, lat] = f.geometry.coordinates;
    const rel = p.related.map((r) => `<li><a href="#" data-open="${esc(r.id)}">${esc(r.title)}</a> <small>${esc(store.kindLabel(r.kind))}</small></li>`).join('');
    return `<div class="pin-popup"><a href="#" data-open="${esc(p.id)}"><b>${esc(p.title)}</b></a>
      ${p.address ? `<div>${esc(String(p.address))}</div>` : ''}
      ${rel ? `<ul>${rel}</ul>` : ''}
      <a href="${streetViewUrl(lat, lon)}" target="_blank" rel="noopener">StreetView ↗</a></div>`;
  }

  function sync() {
    if (!map) return;
    const seen = new Set<string>();
    for (const f of store.places) {
      const id = f.properties.id;
      seen.add(id);
      let m = markers.get(id);
      if (m && markerKinds.get(id) !== f.properties.kind) {
        m.remove();
        m = undefined;
      }
      if (!m) {
        m = new maplibregl.Marker({ color: kindColor(f.properties.kind), draggable: false });
        const el = m.getElement();
        el.addEventListener('click', () => { hover.remove(); store.open(id); });
        el.addEventListener('mouseenter', () => showHover(id));
        el.addEventListener('mouseleave', () => hover.remove());
        const label = document.createElement('div');
        label.className = 'pin-label';
        el.appendChild(label);
        markers.set(id, m);
        markerKinds.set(id, f.properties.kind);
        m.setLngLat(f.geometry.coordinates).addTo(map);
      }
      m.setLngLat(f.geometry.coordinates);
      m.setPopup(new maplibregl.Popup({ offset: 38, closeButton: false, maxWidth: '22rem' }).setHTML(popupHtml(f)));
      m.getElement().querySelector('.pin-label')!.textContent = f.properties.title;
    }
    for (const [id, m] of markers) if (!seen.has(id)) { m.remove(); markers.delete(id); markerKinds.delete(id); }
    highlightCurrent();
  }

  /** The hover tooltip: name, kind, address, and what refers to the place. */
  function showHover(id: string) {
    const f = store.places.find((p) => p.properties.id === id);
    const m = markers.get(id);
    if (!f || !m || m.getPopup()?.isOpen()) return;
    const p = f.properties;
    const rel = p.related.slice(0, 6).map((r) => esc(r.title)).join(', ') + (p.related.length > 6 ? `, +${p.related.length - 6}` : '');
    hover
      .setLngLat(f.geometry.coordinates)
      .setHTML(`<div class="tip"><b>${esc(p.title)}</b> <span class="tip-kind" style="color:${kindColor(p.kind)}">${esc(store.kindLabel(p.kind))}</span>
        ${p.address ? `<div>${esc(String(p.address))}</div>` : ''}
        ${rel ? `<div class="tip-rel">${rel}</div>` : ''}</div>`)
      .addTo(map);
  }

  function updateLabels() {
    showLabels = map.getZoom() >= LABEL_ZOOM;
  }

  function highlightCurrent() {
    const cur = store.currentRecord;
    for (const [id, m] of markers) {
      m.getElement().classList.toggle('current-pin', id === cur?.id);
      m.setDraggable(id === cur?.id);
    }
  }

  async function setGeo(id: string, lat: number, lon: number) {
    const round = (x: number) => Math.round(x * 1e6) / 1e6;
    await api.setField(id, 'geo', [round(lat), round(lon)]);
    await store.refresh();
    store.notify('Pin saved');
  }

  /** Fly to a feature; while the map is hidden (0×0), wait until it shows. */
  let pendingFly: PlaceFeature | null = null;
  /** The record the map last flew to on navigation. */
  let flownTo: string | null = null;
  function flyToFeature(f: PlaceFeature) {
    if (host.clientWidth === 0) return void (pendingFly = f);
    map.flyTo({ center: f.geometry.coordinates, zoom: Math.max(map.getZoom(), LABEL_ZOOM + 1), duration: 600 });
  }

  function onKey(e: KeyboardEvent) {
    if (e.ctrlKey || e.metaKey || e.altKey || !store.places.length) return;
    if (e.key === 'n' || e.key === 'p') {
      cursor = (cursor + (e.key === 'n' ? 1 : -1) + store.places.length) % store.places.length;
      const f = store.places[cursor];
      flyToFeature(f);
      markers.get(f.properties.id)?.togglePopup();
    } else if (e.key === 'Enter' || e.key === 'o') {
      store.open(store.places[cursor].properties.id);
    } else if (e.key === 'f') {
      fitAll();
    } else return;
    e.preventDefault();
  }

  function fitAll() {
    if (!store.places.length) return;
    const b = new maplibregl.LngLatBounds();
    for (const f of store.places) b.extend(f.geometry.coordinates);
    map.fitBounds(b, { padding: 50, maxZoom: 14, duration: 0 });
  }

  // map labels in English where OSM has an English name (countries, cities,
  // rivers…), else the local name (most streets): the style's own text-field
  // prefers the local name in Latin script
  function englishLabels() {
    const name: maplibregl.ExpressionSpecification = ['coalesce', ['get', 'name:en'], ['get', 'name_en'], ['get', 'name']];
    for (const l of map.getStyle().layers) {
      if (l.type !== 'symbol') continue;
      const tf = map.getLayoutProperty(l.id, 'text-field');
      if (tf && JSON.stringify(tf).includes('"name')) map.setLayoutProperty(l.id, 'text-field', name);
    }
  }

  maplibregl.setWorkerUrl(workerUrl);

  onMount(() => {
    map = new maplibregl.Map({
      container: host,
      // vector tiles (OpenFreeMap, no key): raster tiles have their labels
      // baked in the local language, vector ones let us pick it
      style: 'https://tiles.openfreemap.org/styles/liberty',
      center: [2.35, 48.85],
      zoom: 9,
      attributionControl: { compact: true },
    });
    map.addControl(new maplibregl.NavigationControl({ showCompass: false }), 'top-right');
    hover = new maplibregl.Popup({ closeButton: false, closeOnClick: false, offset: 38, className: 'pin-hover', maxWidth: '20rem' });
    map.on('style.load', englishLabels);
    map.on('load', () => { sync(); fitAll(); updateLabels(); });
    map.on('zoom', updateLabels);
    map.on('click', (e: maplibregl.MapMouseEvent) => {
      if (!store.pickingPin || !store.currentRecord) return;
      store.pickingPin = false;
      setGeo(store.currentRecord.id, e.lngLat.lat, e.lngLat.lng);
    });
    host.addEventListener('click', (e) => {
      const a = (e.target as HTMLElement).closest('[data-open]');
      if (a) { e.preventDefault(); store.open(a.getAttribute('data-open')!); }
    });
    store.focusers.map = () => map.getCanvas().focus();
    map.getCanvas().addEventListener('focus', () => (store.focused = 'map'));
    const ro = new ResizeObserver(() => {
      map.resize();
      // a fly asked for while the tab was hidden happens once it shows
      if (pendingFly && host.clientWidth > 0) { const f = pendingFly; pendingFly = null; flyToFeature(f); }
    });
    ro.observe(host);
    return () => { ro.disconnect(); map.remove(); };
  });

  $effect(() => { store.places; sync(); });

  $effect(() => {
    const rec = store.currentRecord;
    if (!map) return;
    highlightCurrent();
    // only the current place can be dragged; re-bind its handler
    for (const [id, h] of dragHandlers) markers.get(id)?.off('dragend', h);
    dragHandlers.clear();
    const m = rec && markers.get(rec.id);
    if (rec && m) {
      const h = () => { const ll = m.getLngLat(); setGeo(rec.id, ll.lat, ll.lng); };
      dragHandlers.set(rec.id, h);
      m.on('dragend', h);
    }
    // fly only when navigating to another record: autosaves and vault refreshes
    // replace currentRecord and places, and must not undo the user's zoom
    if (rec?.id === flownTo) return;
    const f = rec && store.places.find((p) => p.properties.id === rec.id);
    if (f) {
      flownTo = rec!.id;
      flyToFeature(f);
    }
  });

  // "show on map" (store.showOnMap): fly there and open its popup
  $effect(() => {
    const req = store.mapFocus;
    if (!req || !map) return;
    untrack(() => {
      const f = store.places.find((p) => p.properties.id === req.id);
      if (!f) return store.notify('This record has no location (SPC m a to search one)');
      flyToFeature(f);
      const m = markers.get(req.id);
      if (m && !m.getPopup()?.isOpen()) m.togglePopup();
    });
  });
</script>

<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<div class="map" class:picking={store.pickingPin} class:labels={showLabels} bind:this={host} onkeydown={onKey} role="application" aria-label="Map"></div>
{#if store.pickingPin}<div class="pick">Click to place “{store.currentRecord?.title}” — Esc cancels</div>{/if}

<style>
  .map { width: 100%; height: 100%; }
  .map.picking :global(canvas) { cursor: crosshair; }
  .pick { position: absolute; top: .5rem; left: 50%; transform: translateX(-50%); background: var(--bg-alt); border: 1px solid var(--accent); padding: .25rem .6rem; border-radius: 4px; font-size: .8rem; }
  /* the current record's pin: larger, always labelled, above the others */
  .map :global(.current-pin) { z-index: 2; }
  .map :global(.current-pin svg) { transform: scale(1.3); transform-origin: bottom center; filter: drop-shadow(0 0 2px #fff); }
  .map :global(.pin-label) {
    position: absolute; top: 100%; left: 50%; transform: translateX(-50%); margin-top: 1px;
    display: none; white-space: nowrap; pointer-events: none;
    font: 600 11px var(--font-text); color: #000; background: rgba(255, 255, 255, .88);
    padding: 0 .3rem; border-radius: 3px; box-shadow: 0 0 0 1px rgba(0, 0, 0, .15);
  }
  .map.labels :global(.pin-label), .map :global(.current-pin .pin-label) { display: block; }
  .map :global(.pin-hover .maplibregl-popup-content) { padding: .35rem .55rem; font-size: .8rem; color: #000; }
  .map :global(.tip-kind) { font-size: .7rem; text-transform: uppercase; letter-spacing: .05em; margin-left: .3rem; }
  .map :global(.tip-rel) { color: #595959; margin-top: .15rem; }
  .map :global(.pin-popup) { color: #000; font-size: .8rem; }
  .map :global(.pin-popup ul) { margin: .3rem 0; padding-left: 1rem; }
  .map :global(.pin-popup a) { color: #3548cf; }
</style>
