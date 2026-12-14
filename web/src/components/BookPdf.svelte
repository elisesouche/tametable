<script lang="ts">
  // A PDF book, as a column of pages rendered lazily (canvas + text layer, so
  // text can be selected and copied). Pages far from the viewport are freed.
  import * as pdfjs from 'pdfjs-dist';
  import workerUrl from 'pdfjs-dist/build/pdf.worker.min.mjs?url';
  import { onDestroy, untrack } from 'svelte';
  import { bookUrl } from '../lib/api';

  pdfjs.GlobalWorkerOptions.workerSrc = workerUrl;

  let {
    book,
    zoom = 1,
    page = $bindable(1),
    pages = $bindable(0),
  }: { book: string; zoom?: number; page?: number; pages?: number } = $props();

  let scroller = $state<HTMLDivElement>();
  let width = $state(0);
  let error = $state<string | null>(null);
  let doc: pdfjs.PDFDocumentProxy | null = null;
  /** Page 1 at scale 1: placeholders use it until a page's own size is known. */
  let base = $state({ w: 612, h: 792 });
  const PAD = 16;
  const scale = $derived(width > 0 ? Math.max(0.2, ((width - 2 * PAD) / base.w) * zoom) : 0);
  const els: HTMLDivElement[] = [];
  const visible = new Set<number>();
  let observer: IntersectionObserver | null = null;
  /** Where to go once the document is loaded. */
  let pending: number | null = null;
  let loadSeq = 0;

  $effect(() => {
    const id = book;
    untrack(() => load(id));
  });

  async function load(id: string) {
    const mine = ++loadSeq;
    error = null;
    pages = 0;
    visible.clear();
    els.length = 0;
    observer?.disconnect();
    await doc?.loadingTask.destroy();
    doc = null;
    try {
      const d = await pdfjs.getDocument({ url: bookUrl(id), disableAutoFetch: true, rangeChunkSize: 1 << 20 }).promise;
      if (mine !== loadSeq) return void d.loadingTask.destroy();
      const first = await d.getPage(1);
      const vp = first.getViewport({ scale: 1 });
      base = { w: vp.width, h: vp.height };
      doc = d;
      pages = d.numPages;
      queueMicrotask(() => {
        observe();
        goto(pending ?? page ?? 1);
        pending = null;
      });
    } catch (e) {
      if (mine === loadSeq) error = (e as Error).message;
    }
  }

  function observe() {
    observer?.disconnect();
    observer = new IntersectionObserver(
      (entries) => {
        for (const e of entries) {
          const n = Number((e.target as HTMLElement).dataset.page);
          if (e.isIntersecting) {
            visible.add(n);
            void render(n);
          } else {
            visible.delete(n);
            free(n);
          }
        }
      },
      { root: scroller, rootMargin: '150% 0px' },
    );
    for (const el of els) if (el) observer.observe(el);
  }

  // re-render what is visible when the scale changes
  $effect(() => {
    scale;
    untrack(() => {
      for (const n of visible) void render(n);
    });
  });

  async function render(n: number) {
    const el = els[n - 1];
    const s = scale;
    if (!el || !doc || !s || el.dataset.scale === String(s)) return;
    el.dataset.scale = String(s);
    try {
      const p = await doc.getPage(n);
      const vp = p.getViewport({ scale: s });
      const dpr = window.devicePixelRatio || 1;
      const canvas = document.createElement('canvas');
      canvas.width = Math.floor(vp.width * dpr);
      canvas.height = Math.floor(vp.height * dpr);
      canvas.style.width = `${vp.width}px`;
      canvas.style.height = `${vp.height}px`;
      await p.render({ canvas, viewport: vp, transform: dpr !== 1 ? [dpr, 0, 0, dpr, 0, 0] : undefined }).promise;
      if (el.dataset.scale !== String(s)) return; // superseded by a zoom
      const text = document.createElement('div');
      text.className = 'textLayer';
      el.style.setProperty('--total-scale-factor', String(s));
      el.style.width = `${vp.width}px`;
      el.style.height = `${vp.height}px`;
      el.replaceChildren(canvas, text);
      await new pdfjs.TextLayer({ textContentSource: p.streamTextContent(), container: text, viewport: vp }).render();
    } catch (e) {
      if ((e as Error)?.name !== 'RenderingCancelledException') delete el.dataset.scale;
    }
  }

  function free(n: number) {
    const el = els[n - 1];
    if (!el || !el.dataset.scale) return;
    delete el.dataset.scale;
    el.replaceChildren();
  }

  function onScroll() {
    if (!scroller) return;
    const mid = scroller.scrollTop + scroller.clientHeight / 3;
    let lo = 0;
    let hi = Math.min(pages, els.length) - 1;
    // pages are in order: the last one whose top is above the reading line
    while (lo < hi) {
      const m = Math.ceil((lo + hi) / 2);
      if ((els[m]?.offsetTop ?? Infinity) <= mid) lo = m;
      else hi = m - 1;
    }
    page = lo + 1;
  }

  /** Scroll so that page `n` starts at the top. */
  export function goto(n: number) {
    if (!pages) {
      pending = n;
      return;
    }
    const el = els[Math.max(1, Math.min(pages, n)) - 1];
    if (el && scroller) scroller.scrollTop = el.offsetTop - PAD / 2;
  }

  export function scrollBy(dy: number) {
    scroller?.scrollBy({ top: dy });
  }

  export function pageHeight() {
    return scroller?.clientHeight ?? 600;
  }

  onDestroy(() => {
    observer?.disconnect();
    void doc?.loadingTask.destroy();
  });
</script>

<div class="pdf" bind:this={scroller} bind:clientWidth={width} onscroll={onScroll}>
  {#if error}
    <p class="error">Cannot open the PDF: {error}</p>
  {/if}
  {#each { length: pages } as _, i (i)}
    <div
      class="page"
      data-page={i + 1}
      bind:this={els[i]}
      style:width="{base.w * scale}px"
      style:height="{base.h * scale}px"
    ></div>
  {/each}
</div>

<style>
  .pdf { height: 100%; overflow: auto; padding: 8px 16px; background: var(--bg-hover); }
  .page {
    position: relative; margin: 0 auto 10px; background: white; box-shadow: 0 1px 4px rgba(0, 0, 0, .25);
    --scale-round-x: 1px; --scale-round-y: 1px;
  }
  .page :global(canvas) { display: block; }
  .error { color: var(--error); padding: 1rem; }
  /* pdf.js text layer: invisible text over the canvas, for selection */
  .page :global(.textLayer) {
    position: absolute; inset: 0; overflow: clip; opacity: 1; line-height: 1; text-align: initial;
    letter-spacing: normal; word-spacing: normal; text-size-adjust: none; forced-color-adjust: none;
    transform-origin: 0 0; z-index: 0;
    --min-font-size: 1;
    --text-scale-factor: calc(var(--total-scale-factor) * var(--min-font-size));
    --min-font-size-inv: calc(1 / var(--min-font-size));
  }
  .page :global(.textLayer :is(span, br)) {
    color: transparent; position: absolute; white-space: pre; cursor: text; transform-origin: 0% 0%;
  }
  .page :global(.textLayer > :not(.markedContent)),
  .page :global(.textLayer .markedContent span:not(.markedContent)) {
    z-index: 1; --font-height: 0;
    font-size: calc(var(--text-scale-factor) * var(--font-height));
    --scale-x: 1; --rotate: 0deg;
    transform: rotate(var(--rotate)) scaleX(var(--scale-x)) scale(var(--min-font-size-inv));
  }
  .page :global(.textLayer .markedContent) { display: contents; }
  .page :global(.textLayer ::selection) { background: rgba(0, 49, 169, .25); }
</style>
