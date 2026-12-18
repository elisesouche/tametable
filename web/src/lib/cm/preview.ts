// Link previews: hover a link, or `K` on it (like Doom's lookup), to see the
// target's title, kind and the start of its text without leaving the record.
import { StateEffect, StateField, type Extension } from '@codemirror/state';
import { EditorView, hoverTooltip, showTooltip, type Tooltip } from '@codemirror/view';
import { api } from '../api';
import { pageText } from '../bookdoc';
import { bookTarget, excerpt, locLabel, plainText, resolve, type ParsedLink } from '../links';
import { store } from '../store.svelte';
import type { FullRecord } from '../types';
import { linkAt } from './wikilinks';

/** Records already fetched, kept while their hash is current. */
const cache = new Map<string, { record: FullRecord; text: string }>();

async function fetchRecord(id: string) {
  const hit = cache.get(id);
  if (hit && hit.record.hash === store.byId.get(id)?.hash) return hit;
  const got = await api.record(id);
  cache.set(id, got);
  return got;
}

function el(tag: string, cls: string, text = ''): HTMLElement {
  const e = document.createElement(tag);
  e.className = cls;
  e.textContent = text;
  return e;
}

const plain = (line: string) => plainText(line, store.byId, store.books);

/** Cited pages already fetched, by `book#loc`. */
const pages = new Map<string, { loc: string; text: string }>();

/** The text of a cited book page, at most a dozen lines. */
async function bookPreview(book: string, loc: string | null): Promise<HTMLElement | null> {
  const b = store.books.get(book);
  if (!b) return null;
  const key = `${book}#${loc ?? ''}`;
  let u = pages.get(key);
  if (!u) {
    const doc = await api.bookDoc({ book, loc });
    const at = loc ?? doc.section.first_loc;
    u = { loc: at, text: pageText(doc, at) };
    pages.set(key, u);
  }
  const dom = el('div', 'tt-preview');
  const head = el('div', 'tt-preview-head');
  head.append(el('strong', '', b.title), el('span', 'tt-preview-kind', locLabel(u.loc, b.page_offset)));
  dom.append(head);
  const lines = excerpt(u.text, null, 12, 700);
  if (!lines.length) dom.append(el('div', 'tt-preview-empty', 'No text on this page'));
  for (const line of lines) dom.append(el('div', 'tt-preview-line', line || ' '));
  return dom;
}

/** The preview of a link's target, or null if the link is broken. */
async function previewDom(l: ParsedLink): Promise<HTMLElement | null> {
  const book = bookTarget(l.target);
  if (book !== null) return bookPreview(book, l.heading);
  const r = resolve(l.target, store.byId);
  if (!r) return null;
  const { record, text } = await fetchRecord(r.id);
  const dom = el('div', 'tt-preview');
  const head = el('div', 'tt-preview-head');
  head.append(el('strong', '', record.title), el('span', 'tt-preview-kind', store.kindLabel(record.kind)));
  dom.append(head);
  const address = record.fields.address;
  if (typeof address === 'string' && address) dom.append(el('div', 'tt-preview-meta', address));
  const lines = excerpt(text, l.heading);
  if (!lines.length) dom.append(el('div', 'tt-preview-empty', 'Empty record'));
  for (const line of lines) {
    const h = /^(#{1,6})\s+(.*)$/.exec(line);
    dom.append(h ? el('div', 'tt-preview-h', plain(h[2])) : el('div', 'tt-preview-line', plain(line) || ' '));
  }
  return dom;
}

function tooltip(l: ParsedLink, dom: HTMLElement): Tooltip {
  return { pos: l.from, end: l.to, above: true, create: () => ({ dom }) };
}

const hover = hoverTooltip(
  async (view, pos, side) => {
    const l = linkAt(view, pos);
    if (!l || (pos === l.to && side > 0) || (pos === l.from && side < 0)) return null;
    const dom = await previewDom(l).catch(() => null);
    return dom && tooltip(l, dom);
  },
  { hoverTime: 400 },
);

const setPreview = StateEffect.define<Tooltip | null>();

/** The preview opened with `K`; any move or edit closes it. */
const pinned = StateField.define<Tooltip | null>({
  create: () => null,
  update(value, tr) {
    for (const e of tr.effects) if (e.is(setPreview)) return e.value;
    return tr.docChanged || tr.selection ? null : value;
  },
  provide: (f) => showTooltip.from(f),
});

/** `K`: preview the link under the cursor. */
export async function previewAtCursor(view: EditorView) {
  const l = linkAt(view);
  if (!l) return store.notify('No link under the cursor');
  const dom = await previewDom(l).catch((e) => (store.notify(`Cannot preview: ${(e as Error).message}`), null));
  if (!dom) return store.notify(bookTarget(l.target) !== null ? `No book "${bookTarget(l.target)}" in the library` : `No record "${l.target}"`);
  if (linkAt(view)?.from !== l.from) return; // the cursor moved meanwhile
  view.dispatch({ effects: setPreview.of(tooltip(l, dom)) });
}

export function linkPreview(): Extension[] {
  return [
    hover,
    pinned,
    EditorView.domEventHandlers({
      keydown(e, view) {
        if (e.key === 'Escape' && view.state.field(pinned)) view.dispatch({ effects: setPreview.of(null) });
        return false;
      },
    }),
  ];
}
