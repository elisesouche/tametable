<script lang="ts">
  import { onMount } from 'svelte';
  import * as maplibregl from 'maplibre-gl';
  import 'maplibre-gl/dist/maplibre-gl.css';
  import workerUrl from 'maplibre-gl/dist/maplibre-gl-worker.mjs?url';
  import { api } from '../lib/api';
  import { streetViewUrl } from '../lib/links';
  import { store } from '../lib/store.svelte';
  import type { PlaceFeature } from '../lib/types';

  let host: HTMLDivElement;
  let map: maplibregl.Map;
  let markers = new Map<string, maplibregl.Marker>();
  let dragHandlers = new Map<string, () => void>();
  let cursor = 0;

  const esc = (s: string) => s.replace(/[&<>"']/g, (c) => `&#${c.charCodeAt(0)};`);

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
      if (!m) {
        m = new maplibregl.Marker({ color: '#c678dd', draggable: false });
        m.getElement().addEventListener('click', () => store.open(id));
        markers.set(id, m);
        m.setLngLat(f.geometry.coordinates).addTo(map);
      }
      m.setLngLat(f.geometry.coordinates);
      m.setPopup(new maplibregl.Popup({ offset: 24, closeButton: false }).setHTML(popupHtml(f)));
      m.getElement().title = f.properties.title;
    }
    for (const [id, m] of markers) if (!seen.has(id)) { m.remove(); markers.delete(id); }
    highlightCurrent();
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

  function flyToFeature(f: PlaceFeature) {
    map.flyTo({ center: f.geometry.coordinates, zoom: Math.max(map.getZoom(), 13), duration: 600 });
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

  maplibregl.setWorkerUrl(workerUrl);

  onMount(() => {
    map = new maplibregl.Map({
      container: host,
      style: {
        version: 8,
        sources: {
          osm: {
            type: 'raster',
            tiles: ['https://tile.openstreetmap.org/{z}/{x}/{y}.png'],
            tileSize: 256,
            maxzoom: 19,
            attribution: '© OpenStreetMap contributors',
          },
        },
        layers: [{ id: 'osm', type: 'raster', source: 'osm' }],
      },
      center: [2.35, 48.85],
      zoom: 9,
      attributionControl: { compact: true },
    });
    map.addControl(new maplibregl.NavigationControl({ showCompass: false }), 'top-right');
    map.on('load', () => { sync(); fitAll(); });
    map.on('click', (e: maplibregl.MapMouseEvent) => {
      if (!store.pickingPin || store.currentRecord?.kind !== 'place') return;
      store.pickingPin = false;
      setGeo(store.currentRecord.id, e.lngLat.lat, e.lngLat.lng);
    });
    host.addEventListener('click', (e) => {
      const a = (e.target as HTMLElement).closest('[data-open]');
      if (a) { e.preventDefault(); store.open(a.getAttribute('data-open')!); }
    });
    store.focusers.map = () => map.getCanvas().focus();
    map.getCanvas().addEventListener('focus', () => (store.focused = 'map'));
    const ro = new ResizeObserver(() => map.resize());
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
    const f = rec && store.places.find((p) => p.properties.id === rec.id);
    if (f) flyToFeature(f);
  });
</script>

<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<div class="map" class:picking={store.pickingPin} bind:this={host} onkeydown={onKey} role="application" aria-label="Map"></div>
{#if store.pickingPin}<div class="pick">Click to place “{store.currentRecord?.title}” — Esc cancels</div>{/if}

<style>
  .map { width: 100%; height: 100%; }
  .map.picking :global(canvas) { cursor: crosshair; }
  .pick { position: absolute; top: .5rem; left: 50%; transform: translateX(-50%); background: var(--bg-alt); border: 1px solid var(--accent); padding: .25rem .6rem; border-radius: 4px; font-size: .8rem; }
  .map :global(.current-pin svg path) { fill: #e5c07b; }
  .map :global(.pin-popup) { color: #222; font-size: .8rem; }
  .map :global(.pin-popup ul) { margin: .3rem 0; padding-left: 1rem; }
  .map :global(.pin-popup a) { color: #3866b0; }
</style>
