// [[wikilinks]]: shown as their target's title unless the cursor is on them,
// completed on `[[`, followed with `gd` or a click.
import {
  acceptCompletion,
  autocompletion,
  closeCompletion,
  moveCompletionSelection,
  startCompletion,
  type Completion,
  type CompletionContext,
  type CompletionResult,
} from '@codemirror/autocomplete';
import { Prec, RangeSetBuilder, StateEffect, type Extension } from '@codemirror/state';
import { Decoration, EditorView, keymap, ViewPlugin, WidgetType, type DecorationSet, type ViewUpdate } from '@codemirror/view';
import { api } from '../api';
import { orderless } from '../orderless';
import { store } from '../store.svelte';
import { BOOK_PREFIX, bookTarget, linkLabel, locLabel, parseLinks, resolve, type ParsedLink } from '../links';
import type { Book, Summary } from '../types';

export interface WikilinkOptions {
  records: () => Map<string, Summary>;
  /** Library books, for `[[book:…#…]]` citations. */
  books: () => Map<string, Book>;
  follow: (target: string, heading: string | null) => void;
}

/** Dispatch this when the record list changes, to relabel links. */
export const refreshLinks = StateEffect.define<null>();

class LinkWidget extends WidgetType {
  constructor(
    readonly label: string,
    readonly target: string,
    readonly heading: string | null,
    readonly broken: boolean,
    readonly embed: boolean,
    readonly book: boolean,
    readonly follow: (t: string, h: string | null) => void,
  ) {
    super();
  }
  eq(o: LinkWidget) {
    return (
      o.label === this.label &&
      o.target === this.target &&
      o.heading === this.heading &&
      o.broken === this.broken &&
      o.embed === this.embed &&
      o.book === this.book
    );
  }
  toDOM() {
    const a = document.createElement('span');
    a.className =
      'cm-wl' + (this.broken ? ' cm-wl-broken' : '') + (this.embed ? ' cm-wl-embed' : '') + (this.book ? ' cm-wl-book' : '');
    a.textContent = this.label;
    if (this.broken) a.title = this.book ? `No book "${this.target}" in the library` : `No record "${this.target}"`;
    a.addEventListener('mousedown', (e) => {
      e.preventDefault();
      this.follow(this.target, this.heading);
    });
    return a;
  }
  ignoreEvent() {
    return false;
  }
}

function build(view: EditorView, opts: WikilinkOptions): DecorationSet {
  const records = opts.records();
  const books = opts.books();
  const head = view.state.selection.main.head;
  const b = new RangeSetBuilder<Decoration>();
  for (const { from, to } of view.visibleRanges) {
    for (let pos = from; pos <= to; ) {
      const line = view.state.doc.lineAt(pos);
      for (const l of parseLinks(line.text, line.from)) {
        const book = bookTarget(l.target);
        const broken = book !== null ? !books.has(book) : !resolve(l.target, records);
        if (head >= l.from && head <= l.to) {
          b.add(l.from, l.to, Decoration.mark({ class: 'cm-wl-raw' + (broken ? ' cm-wl-broken' : '') }));
        } else {
          const label = linkLabel(l, records, books);
          const w = new LinkWidget(label, l.target, l.heading, broken, l.embed, book !== null, opts.follow);
          b.add(l.from, l.to, Decoration.replace({ widget: w }));
        }
      }
      pos = line.to + 1;
    }
  }
  return b.finish();
}

function plugin(opts: WikilinkOptions) {
  return ViewPlugin.fromClass(
    class {
      decorations: DecorationSet;
      constructor(view: EditorView) {
        this.decorations = build(view, opts);
      }
      update(u: ViewUpdate) {
        const refreshed = u.transactions.some((t) => t.effects.some((e) => e.is(refreshLinks)));
        if (u.docChanged || u.viewportChanged || u.selectionSet || refreshed) {
          this.decorations = build(u.view, opts);
        }
      }
    },
    { decorations: (v) => v.decorations },
  );
}

/** The link under the cursor, if any. */
export function linkAt(view: EditorView, pos = view.state.selection.main.head): ParsedLink | undefined {
  const line = view.state.doc.lineAt(pos);
  return parseLinks(line.text, line.from).find((l) => pos >= l.from && pos <= l.to);
}

/** The locator part of a citation being typed: `[[book:<id>#…`. */
const LOC_RE = /\[\[book:([^\]|#\n]+)#([^\]|\n]*)$/;

/** Completes the locator: a typed page, TOC entries, full-text hits. */
async function bookLocs(opts: WikilinkOptions, ctx: CompletionContext): Promise<CompletionResult | null> {
  const m = ctx.matchBefore(LOC_RE);
  if (!m) return null;
  const [, id, query] = LOC_RE.exec(m.text)!;
  const book = opts.books().get(id.trim());
  if (!book) return null;
  const from = m.to - query.length;
  const close = ctx.state.sliceDoc(ctx.pos, ctx.pos + 2) === ']]' ? '' : ']]';
  const options: Completion[] = [];
  const seen = new Set<string>();
  const add = (loc: string, label: string, detail: string) => {
    if (seen.has(loc)) return;
    seen.add(loc);
    options.push({
      label,
      detail,
      boost: -options.length,
      apply: (view, _c, f, t) => {
        const insert = loc + close;
        view.dispatch({ changes: { from: f, to: t, insert }, selection: { anchor: f + insert.length + (close ? 0 : 2) } });
      },
    });
  };
  const q = query.trim();
  const isPage = /^\d+$/.test(q);
  // A typed number is the printed page; the citation holds the PDF page.
  if (isPage && book.pdf) add(String(Number(q) + book.page_offset), 'p. ' + q, 'page');
  try {
    // the book's sections: each one starts at a page (or an anchor) a citation can name
    const sections = store.bookDocs.filter((s) => s.book === book.id);
    const ranked = q ? orderless(q, sections.map((s) => ({ label: s.title, s })), 30).map((x) => x.item.s) : sections.slice(0, 30);
    for (const s of ranked) add(s.first_loc, s.title, locLabel(s.first_loc, book.page_offset));
    if (q.length >= 3 && !isPage) {
      for (const h of await api.searchBooks(q, { book: book.id, limit: 12 })) {
        if (h.loc) add(h.loc, h.label, h.snippet.slice(0, 60));
      }
    }
  } catch {
    // no index or no TOC: only a typed page is offered
  }
  if (ctx.aborted || !options.length) return null;
  return { from, filter: false, options };
}

function completion(opts: WikilinkOptions) {
  return (ctx: CompletionContext): CompletionResult | null | Promise<CompletionResult | null> => {
    const line = ctx.state.doc.lineAt(ctx.pos);
    if (LOC_RE.test(line.text.slice(0, ctx.pos - line.from))) return bookLocs(opts, ctx);
    const m = ctx.matchBefore(/\[\[[^[\]|#\n]*$/);
    if (!m) return null;
    const query = m.text.slice(2);
    const from = m.from + 2;
    const close = ctx.state.sliceDoc(ctx.pos, ctx.pos + 2) === ']]' ? '' : ']]';
    const all = [...opts.records().values()];
    const ranked = query
      ? orderless(query, all.map((r) => ({ label: r.title, search: [r.id, ...r.aliases].join(' '), r })), 40).map((x) => x.item.r)
      : all.slice(0, 40);
    const records: Completion[] = ranked.map((r, i) => ({
      label: r.title,
      detail: r.kind,
      boost: -i,
      apply: (view, _c, f, t) => {
        const insert = r.id + close;
        view.dispatch({ changes: { from: f, to: t, insert }, selection: { anchor: f + insert.length + (close ? 0 : 2) } });
      },
    }));
    // Books: picking one writes `book:<id>#` and reopens the popup for the locator.
    const explicit = query.startsWith(BOOK_PREFIX);
    const bq = explicit ? query.slice(BOOK_PREFIX.length) : query;
    const books = [...opts.books().values()];
    const rankedBooks =
      explicit && !bq
        ? books
        : bq
          ? orderless(bq, books.map((b) => ({ label: b.title, search: b.id, b })), 15).map((x) => x.item.b)
          : [];
    const bookOpts: Completion[] = rankedBooks.map((b, i) => ({
      label: b.title,
      detail: 'book',
      boost: -i - (explicit ? 0 : 50),
      apply: (view, _c, f, t) => {
        const insert = BOOK_PREFIX + b.id + '#';
        view.dispatch({ changes: { from: f, to: t, insert }, selection: { anchor: f + insert.length } });
        setTimeout(() => startCompletion(view));
      },
    }));
    return { from, filter: false, options: explicit ? bookOpts : [...records, ...bookOpts] };
  };
}

/**
 * Doom's company/corfu keys on top of the default ones (arrows, Enter): C-n / C-p
 * move, TAB accepts, ESC closes the popup and still leaves insert mode. Each one
 * returns false when no popup is open, so vim and the outline keys get the key.
 * Listed before `autocompletion()`, so they run before its own keymap.
 */
const completionKeys = Prec.highest(
  keymap.of([
    { key: 'Ctrl-n', run: moveCompletionSelection(true) },
    { key: 'Ctrl-p', run: moveCompletionSelection(false) },
    { key: 'Tab', run: acceptCompletion },
    { key: 'Escape', run: (v) => (closeCompletion(v), false) },
  ]),
);

export function wikilinks(opts: WikilinkOptions): Extension[] {
  return [plugin(opts), completionKeys, autocompletion({ override: [completion(opts)], icons: false })];
}
