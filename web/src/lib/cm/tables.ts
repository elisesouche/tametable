// GFM tables drawn as a grid. Like links, the raw Markdown comes back while
// the cursor is inside the table. Block replacements must come from a
// StateField (see decor.ts).
import { EditorState, StateField, type Extension, type Range } from '@codemirror/state';
import { Decoration, EditorView, WidgetType, type DecorationSet } from '@codemirror/view';
import { bookTarget, linkLabel, parseLinks, resolve } from '../links';
import { findTables, type Align } from '../table';
import type { WikilinkOptions } from './wikilinks';
import { refreshLinks } from './wikilinks';

/** A cell's inline content: text runs and links, already labelled. */
type Run = { text: string; link?: { target: string; heading: string | null; broken: boolean; book: boolean } };

interface Grid {
  align: Align[];
  header: Run[][];
  rows: Run[][][];
}

const INLINE = /(`+)(.+?)\1|(\*\*|__)(.+?)\3|(\*|_)(.+?)\5|~~(.+?)~~/g;

/** Inline Markdown (code, bold, italic, strike) into `el`. */
function inline(el: HTMLElement, text: string) {
  let at = 0;
  for (const m of text.matchAll(INLINE)) {
    if (m.index > at) el.append(text.slice(at, m.index));
    if (m[1]) {
      const c = document.createElement('code');
      c.textContent = m[2].trim();
      el.append(c);
    } else {
      const tag = m[3] ? 'strong' : m[5] ? 'em' : 's';
      const e = document.createElement(tag);
      inline(e, m[4] ?? m[6] ?? m[7]);
      el.append(e);
    }
    at = m.index + m[0].length;
  }
  if (at < text.length) el.append(text.slice(at));
}

class TableWidget extends WidgetType {
  constructor(
    readonly grid: Grid,
    readonly key: string,
    readonly follow: WikilinkOptions['follow'],
  ) {
    super();
  }
  eq(o: TableWidget) {
    return o.key === this.key;
  }
  toDOM() {
    const wrap = document.createElement('div');
    wrap.className = 'cm-table';
    const table = document.createElement('table');
    const cell = (tag: 'th' | 'td', runs: Run[], i: number) => {
      const c = document.createElement(tag);
      const a = this.grid.align[i];
      if (a) c.style.textAlign = a;
      for (const r of runs) {
        if (!r.link) {
          inline(c, r.text);
          continue;
        }
        const l = r.link;
        const s = document.createElement('span');
        s.className = 'cm-wl' + (l.broken ? ' cm-wl-broken' : '') + (l.book ? ' cm-wl-book' : '');
        s.textContent = r.text;
        s.addEventListener('mousedown', (e) => {
          e.preventDefault();
          e.stopPropagation();
          this.follow(l.target, l.heading);
        });
        c.append(s);
      }
      return c;
    };
    const thead = table.createTHead().insertRow();
    this.grid.header.forEach((runs, i) => thead.append(cell('th', runs, i)));
    const tbody = table.createTBody();
    for (const row of this.grid.rows) {
      const tr = tbody.insertRow();
      row.forEach((runs, i) => tr.append(cell('td', runs, i)));
    }
    wrap.append(table);
    return wrap;
  }
  // clicks fall through to the editor, which moves the cursor in and reveals the source
  ignoreEvent() {
    return false;
  }
}

function frontmatterLines(lines: string[]): number {
  if (lines.length < 2 || lines[0].trim() !== '---') return 0;
  for (let i = 1; i < lines.length; i++) {
    const t = lines[i].trim();
    if (t === '---' || t === '...') return i + 1;
  }
  return 0;
}

function build(state: EditorState, opts: WikilinkOptions): DecorationSet {
  const doc = state.doc;
  const text = doc.toString();
  if (!text.includes('|')) return Decoration.none;
  const lines = text.split('\n');
  const records = opts.records();
  const books = opts.books();
  const runs = (cell: string): Run[] => {
    const out: Run[] = [];
    let at = 0;
    for (const l of parseLinks(cell)) {
      if (l.from > at) out.push({ text: cell.slice(at, l.from) });
      const book = bookTarget(l.target);
      const broken = book !== null ? !books.has(book) : !resolve(l.target, records);
      out.push({
        text: linkLabel(l, records, books),
        link: { target: l.target, heading: l.heading, broken, book: book !== null },
      });
      at = l.to;
    }
    if (at < cell.length) out.push({ text: cell.slice(at) });
    return out;
  };
  const head = state.selection.main.head;
  const decos: Range<Decoration>[] = [];
  for (const t of findTables(lines, frontmatterLines(lines))) {
    const from = doc.line(t.start + 1).from;
    const to = doc.line(t.end + 1).to;
    if (head >= from && head <= to) continue; // editing: show the source
    const grid: Grid = { align: t.align, header: t.header.map(runs), rows: t.rows.map((r) => r.map(runs)) };
    const widget = new TableWidget(grid, JSON.stringify(grid), opts.follow);
    decos.push(Decoration.replace({ widget, block: true }).range(from, to));
  }
  return Decoration.set(decos);
}

/** Render GFM tables, with links labelled and followable like `wikilinks`. */
export function tables(opts: WikilinkOptions): Extension {
  const field = StateField.define<DecorationSet>({
    create: (s) => build(s, opts),
    update: (d, tr) =>
      tr.docChanged || tr.selection || tr.effects.some((e) => e.is(refreshLinks)) ? build(tr.state, opts) : d,
    provide: (f) => EditorView.decorations.from(f),
  });
  // Vertical motion (vim j/k) steps over a block widget: a move from the line
  // above a table to the line below it (or back) lands inside it instead.
  const enter = EditorState.transactionFilter.of((tr) => {
    if (tr.docChanged || !tr.selection || tr.selection.ranges.length > 1) return tr;
    const doc = tr.startState.doc;
    const a = doc.lineAt(tr.startState.selection.main.head).number;
    const b = doc.lineAt(tr.selection.main.head).number;
    if (Math.abs(a - b) < 2) return tr;
    let to: number | null = null;
    tr.startState.field(field).between(0, doc.length, (from, end) => {
      const first = doc.lineAt(from).number;
      const last = doc.lineAt(end).number;
      if (a === first - 1 && b === last + 1) to = from;
      else if (a === last + 1 && b === first - 1) to = doc.line(last).from;
    });
    if (to === null) return tr;
    const sel = tr.selection.main;
    const anchor = sel.empty ? to : sel.anchor; // visual mode keeps its anchor
    return [tr, { selection: { anchor, head: to }, sequential: true }];
  });
  return [field, enter];
}
