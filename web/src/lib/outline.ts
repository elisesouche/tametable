// Org-style outline structure over Markdown text: ATX headings and list items
// as one tree, for navigation, folding and structure editing. Pure and
// line-based (no CodeMirror), so it is unit-tested in outline.test.ts.
//
// Line numbers are 0-based indexes into `lines`. A node's `end` is the last
// non-blank line of its subtree (trailing blank lines are separators, not
// content: they stay in place when subtrees move).

const HEADING = /^(#{1,6})(?:[ \t]+|$)/;
const ITEM = /^([ \t]*)([-+*]|(\d{1,9})([.)]))(?:([ \t]+)(?:\[([ xX])\](?=[ \t]|$)[ \t]?)?|$)/;
const FENCE = /^[ \t]*(`{3,}|~{3,})/;
const HRULE = /^[ \t]*([-*_])([ \t]*\1){2,}[ \t]*$/;

export interface Heading {
  kind: 'heading';
  line: number;
  level: number; // 1..6
  text: string;
}

export interface Item {
  kind: 'item';
  line: number;
  indent: number; // column of the bullet
  marker: string; // "-", "+", "*", "3." or "3)"
  num: number | null; // ordered lists
  delim: string | null; // "." or ")"
  check: string | null; // " ", "x" or "X" for task items
  content: number; // column where the item's text starts (after the checkbox)
  child: number; // column a child item or continuation line must reach
}

export type Node = Heading | Item;

export interface Cursor {
  line: number;
  ch: number;
}

/** The result of an editing operation: the new lines and where the cursor goes. */
export interface Edit {
  lines: string[];
  cursor: Cursor;
}

const blank = (s: string) => !s.trim();
const indentOf = (s: string) => s.length - s.trimStart().length;

export class Outline {
  readonly lines: string[];
  /** First line after the frontmatter. */
  readonly body: number;
  /** Lines in the frontmatter or in fenced code: never headings or items. */
  private readonly opaque: boolean[];
  private readonly memo = new Map<number, Node | null>();

  constructor(lines: string[]) {
    this.lines = lines;
    this.opaque = new Array(lines.length).fill(false);
    let body = 0;
    if (lines.length > 1 && lines[0].trim() === '---') {
      const close = lines.findIndex((l, i) => i > 0 && (l.trim() === '---' || l.trim() === '...'));
      if (close > 0) body = close + 1;
    }
    this.body = body;
    for (let i = 0; i < body; i++) this.opaque[i] = true;
    let fence: string | null = null;
    for (let i = body; i < lines.length; i++) {
      const m = FENCE.exec(lines[i]);
      if (fence) {
        this.opaque[i] = true;
        if (m && m[1][0] === fence[0] && m[1].length >= fence.length && !lines[i].trim().slice(m[1].length).trim()) {
          fence = null;
        }
      } else if (m) {
        this.opaque[i] = true;
        fence = m[1];
      }
    }
  }

  static of(text: string) {
    return new Outline(text.split('\n'));
  }

  get length() {
    return this.lines.length;
  }

  /** The heading or list item that starts at line `i`. */
  node(i: number): Node | null {
    if (i < this.body || i >= this.lines.length || this.opaque[i]) return null;
    if (this.memo.has(i)) return this.memo.get(i)!;
    const s = this.lines[i];
    let n: Node | null = null;
    const h = HEADING.exec(s);
    if (h) {
      n = { kind: 'heading', line: i, level: h[1].length, text: s.slice(h[0].length).replace(/[ \t]+#+[ \t]*$/, '').trim() };
    } else if (!HRULE.test(s)) {
      const m = ITEM.exec(s);
      if (m) {
        const indent = m[1].length;
        const marker = m[2];
        const spaces = m[5] ?? '';
        n = {
          kind: 'item',
          line: i,
          indent,
          marker,
          num: m[3] ? Number(m[3]) : null,
          delim: m[4] ?? null,
          check: m[6] ?? null,
          content: m[0].length,
          child: indent + marker.length + Math.max(1, Math.min(spaces.length, 4)),
        };
      }
    }
    this.memo.set(i, n);
    return n;
  }

  heading(i: number): Heading | null {
    const n = this.node(i);
    return n?.kind === 'heading' ? n : null;
  }

  item(i: number): Item | null {
    const n = this.node(i);
    return n?.kind === 'item' ? n : null;
  }

  headings(): Heading[] {
    const out: Heading[] = [];
    for (let i = this.body; i < this.lines.length; i++) {
      const h = this.heading(i);
      if (h) out.push(h);
    }
    return out;
  }

  /** Last non-blank line in [from, to], or `from` when they are all blank. */
  private lastContent(from: number, to: number) {
    for (let i = to; i > from; i--) if (!blank(this.lines[i])) return i;
    return from;
  }

  /** The line after a node's subtree (untrimmed: trailing blank lines included). */
  private stop(n: Node): number {
    const L = this.lines;
    if (n.kind === 'heading') {
      for (let i = n.line + 1; i < L.length; i++) {
        const h = this.heading(i);
        if (h && h.level <= n.level) return i;
      }
      return L.length;
    }
    let last = n.line; // last line that belongs to the item
    for (let i = n.line + 1; i < L.length; i++) {
      const s = L[i];
      if (blank(s)) continue;
      if (this.heading(i)) return last + 1;
      if (indentOf(s) > n.indent) {
        last = i;
        continue;
      }
      // lazy continuation: unindented text right after the item's text
      const lazy = last === i - 1 && !this.node(i) && !this.opaque[i] && !HRULE.test(s) && !FENCE.test(s);
      if (!lazy) return last + 1;
      last = i;
    }
    return last + 1;
  }

  /** Last non-blank line of the node's subtree. */
  end(n: Node): number {
    return this.lastContent(n.line, this.stop(n) - 1);
  }

  /** The innermost node whose subtree contains line `i` (an item, else the section's heading). */
  at(i: number): Node | null {
    const own = this.node(i);
    if (own) return own;
    for (let j = i - 1; j >= this.body; j--) {
      const n = this.node(j);
      if (!n) continue;
      if (n.kind === 'heading') return n;
      if (this.end(n) >= i) return n;
    }
    return null;
  }

  parent(n: Node): Node | null {
    for (let j = n.line - 1; j >= this.body; j--) {
      const p = this.node(j);
      if (!p) continue;
      if (p.kind === 'heading') {
        if (n.kind === 'item' || p.level < n.level) return p;
      } else if (n.kind === 'item' && p.indent < n.indent && this.end(p) >= n.line) {
        return p;
      }
    }
    return null;
  }

  next(n: Node): Node | null {
    const s = this.stop(n);
    if (n.kind === 'heading') {
      const h = s < this.lines.length ? this.heading(s) : null;
      return h && h.level === n.level ? h : null;
    }
    for (let i = s; i < this.lines.length; i++) {
      if (blank(this.lines[i])) continue;
      const it = this.item(i);
      return it && it.indent === n.indent ? it : null;
    }
    return null;
  }

  prev(n: Node): Node | null {
    for (let j = n.line - 1; j >= this.body; j--) {
      const p = this.node(j);
      if (!p) continue;
      if (n.kind === 'heading') {
        if (p.kind !== 'heading' || p.level > n.level) continue;
        return p.level === n.level ? p : null;
      }
      if (p.kind === 'heading') return null;
      if (p.indent > n.indent) continue;
      if (p.indent < n.indent) return null;
      return this.next(p)?.line === n.line ? p : null;
    }
    return null;
  }

  /** Direct children of the same kind: sub-headings of a heading, sub-items of an item. */
  children(n: Node): Node[] {
    const out: Node[] = [];
    const stop = this.stop(n);
    let c: Node | null = null;
    for (let i = n.line + 1; i < stop && !c; i++) {
      const x = this.node(i);
      if (x && x.kind === n.kind && this.parent(x)?.line === n.line) c = x;
    }
    for (; c && c.line < stop; c = this.next(c)) out.push(c);
    return out;
  }

  /** Siblings of `n` (itself included), in order. */
  siblings(n: Node): Node[] {
    let first = n;
    for (let p = this.prev(first); p; p = this.prev(first)) first = p;
    const out: Node[] = [];
    for (let c: Node | null = first; c; c = this.next(c)) out.push(c);
    return out;
  }

  /** Last non-blank line of a heading's own text, before its first sub-heading. */
  bodyEnd(h: Heading): number {
    const kids = this.children(h);
    return kids.length ? this.lastContent(h.line, kids[0].line - 1) : this.end(h);
  }

  /** Lines `[from, to]` hidden when `n` is folded, or null when it has nothing to hide. */
  foldRange(n: Node): [number, number] | null {
    const e = this.end(n);
    return e > n.line ? [n.line, e] : null;
  }

  /** Heading level for a new heading at line `i`: one below the enclosing section. */
  levelAt(i: number): number {
    for (let j = i - 1; j >= this.body; j--) {
      const h = this.heading(j);
      if (h) return Math.min(h.level + 1, 6);
    }
    return 1;
  }
}

// ------------------------------------------------------------ editing

/** The node an operation at line `i` applies to: the one starting there, else the enclosing item. */
function target(o: Outline, i: number): Node | null {
  const n = o.at(i);
  return n && (n.line === i || n.kind === 'item') ? n : null;
}

/** Shift lines [from, to] right (`d` > 0) or left, keeping blank lines blank. */
function shift(lines: string[], from: number, to: number, d: number) {
  for (let i = from; i <= to; i++) {
    const s = lines[i];
    if (blank(s)) continue;
    lines[i] = d > 0 ? ' '.repeat(d) + s : s.slice(Math.min(-d, indentOf(s)));
  }
}

/** Replace an item's marker, re-indenting its other lines when the marker's width changes. */
function setMarker(o: Outline, lines: string[], it: Item, marker: string) {
  if (marker === it.marker) return;
  const at = it.indent;
  lines[it.line] = lines[it.line].slice(0, at) + marker + lines[it.line].slice(at + it.marker.length);
  const d = marker.length - it.marker.length;
  if (d) shift(lines, it.line + 1, o.end(it), d);
}

/**
 * Renumber the ordered list that the item at `line` belongs to (no-op for
 * bullets), from `start` or else from its first item's number.
 */
function renumber(lines: string[], line: number, start?: number | null): string[] {
  const o = new Outline(lines);
  const it = o.item(line);
  if (!it) return lines;
  const sibs = o.siblings(it) as Item[];
  if (sibs[0].num == null) return lines;
  const out = [...lines];
  const first = start ?? sibs[0].num;
  // bottom-up, so earlier line numbers stay valid
  for (let k = sibs.length - 1; k >= 0; k--) {
    const s = sibs[k];
    if (s.num != null) setMarker(o, out, s, `${first + k}${s.delim}`);
  }
  return out;
}

const clampCh = (ch: number) => Math.max(0, ch);

/** org-metaleft / org-metaright (M-h / M-l), and with `subtree` the shift variants (M-H / M-L). */
export function shiftLevel(lines: string[], cur: Cursor, dir: -1 | 1, subtree = false): Edit | null {
  const o = new Outline(lines);
  const n = target(o, cur.line);
  if (!n) return null;
  const out = [...lines];
  if (n.kind === 'heading') {
    const end = subtree ? o.end(n) : n.line;
    const hs = o.headings().filter((h) => h.line >= n.line && h.line <= end);
    if (hs.some((h) => h.level + dir < 1 || h.level + dir > 6)) return null;
    for (const h of hs) out[h.line] = dir > 0 ? '#' + out[h.line] : out[h.line].slice(1);
    return { lines: out, cursor: { line: cur.line, ch: clampCh(cur.ch + (cur.line === n.line ? dir : 0)) } };
  }
  // items always move with their children
  let d: number;
  if (dir > 0) {
    const p = o.prev(n);
    if (!p || p.kind !== 'item') return null; // org: cannot indent the first item
    d = p.child - n.indent;
  } else {
    const p = o.parent(n);
    if (!p || p.kind !== 'item') return null;
    d = p.indent - n.indent;
  }
  if (d === 0) return null;
  const following = o.next(n)?.line;
  const oldStart = (o.siblings(n)[0] as Item).num;
  shift(out, n.line, o.end(n), d);
  // the item's new list: a fresh sublist starts at 1
  const shifted = new Outline(out);
  const fresh = !shifted.prev(shifted.item(n.line)!);
  let res = renumber(out, n.line, fresh ? 1 : null);
  if (following != null) res = renumber(res, following, oldStart);
  const prevLine = dir > 0 ? o.prev(n)?.line : o.parent(n)?.line;
  if (prevLine != null) res = renumber(res, prevLine, dir > 0 ? oldStart : null);
  const moved = cur.line >= n.line && cur.line <= o.end(n) && !blank(lines[cur.line]);
  return { lines: res, cursor: { line: cur.line, ch: clampCh(cur.ch + (moved ? d : 0)) } };
}

/**
 * org-metaup / org-metadown (M-k / M-j): swap a heading's subtree or an item
 * (with its children) with its previous or next sibling. Elsewhere, move the
 * line itself.
 */
export function moveNode(lines: string[], cur: Cursor, dir: -1 | 1): Edit | null {
  const o = new Outline(lines);
  const n = target(o, cur.line);
  if (!n) return moveLine(lines, cur, dir);
  const other = dir > 0 ? o.next(n) : o.prev(n);
  if (!other) return null;
  const [a, b] = dir > 0 ? [n, other] : [other, n];
  const aEnd = o.end(a);
  const bEnd = o.end(b);
  const A = lines.slice(a.line, aEnd + 1);
  const gap = lines.slice(aEnd + 1, b.line);
  const B = lines.slice(b.line, bEnd + 1);
  let out = [...lines.slice(0, a.line), ...B, ...gap, ...A, ...lines.slice(bEnd + 1)];
  const line = dir > 0 ? cur.line + B.length + gap.length : cur.line - (A.length + gap.length);
  if (n.kind === 'item') out = renumber(out, a.line, (o.siblings(n)[0] as Item).num);
  return { lines: out, cursor: { line, ch: cur.ch } };
}

function moveLine(lines: string[], cur: Cursor, dir: -1 | 1): Edit | null {
  const j = cur.line + dir;
  const o = new Outline(lines);
  if (j < o.body || j >= lines.length || cur.line < o.body) return null;
  const out = [...lines];
  [out[cur.line], out[j]] = [out[j], out[cur.line]];
  return { lines: out, cursor: { line: j, ch: cur.ch } };
}

/**
 * Doom's +org/insert-item-below / -above (C-RET / C-S-RET): a new sibling
 * item or heading after the current subtree, or before it. The cursor ends
 * where the new text goes.
 */
export function insertSibling(lines: string[], cur: Cursor, dir: -1 | 1): Edit | null {
  const o = new Outline(lines);
  const n = target(o, cur.line) ?? o.at(cur.line);
  if (!n) return null;
  let out: string[];
  let line: number;
  let text: string;
  if (n.kind === 'item') {
    const marker = n.num != null ? `${n.num + (dir > 0 ? 1 : 0)}${n.delim}` : n.marker;
    text = ' '.repeat(n.indent) + marker + ' ' + (n.check != null ? '[ ] ' : '');
    line = dir > 0 ? o.end(n) + 1 : n.line;
    out = [...lines.slice(0, line), text, ...lines.slice(line)];
    if (n.num != null) out = renumber(out, line);
    text = out[line];
    return { lines: out, cursor: { line, ch: text.length } };
  }
  text = '#'.repeat(n.level) + ' ';
  if (dir > 0) {
    const at = o.end(n) + 1;
    const ins = ['', text];
    if (at < lines.length && !blank(lines[at])) ins.push('');
    out = [...lines.slice(0, at), ...ins, ...lines.slice(at)];
    line = at + 1;
  } else {
    const ins = [text, ''];
    const pad = n.line > 0 && !blank(lines[n.line - 1]) ? [''] : [];
    out = [...lines.slice(0, n.line), ...pad, ...ins, ...lines.slice(n.line)];
    line = n.line + pad.length;
  }
  return { lines: out, cursor: { line, ch: text.length } };
}

/** Toggle a task item's checkbox. With `add`, give a plain item a checkbox. */
export function toggleCheckbox(lines: string[], cur: Cursor, add = false): Edit | null {
  const o = new Outline(lines);
  const n = o.at(cur.line);
  if (!n || n.kind !== 'item') return null;
  const out = [...lines];
  const s = lines[n.line];
  if (n.check != null) {
    const at = s.indexOf('[', n.indent + n.marker.length);
    out[n.line] = s.slice(0, at + 1) + (n.check === ' ' ? 'x' : ' ') + s.slice(at + 2);
    return { lines: out, cursor: cur };
  }
  if (!add) return null;
  const at = n.content;
  const pre = s.slice(0, at);
  out[n.line] = (/[ \t]$/.test(pre) ? pre : pre + ' ') + '[ ] ' + s.slice(at);
  const d = out[n.line].length - s.length;
  return { lines: out, cursor: { line: cur.line, ch: cur.line === n.line && cur.ch >= at ? cur.ch + d : cur.ch } };
}

const BULLETS = ['-', '+', '*', '1.', '1)'];

/** org-cycle-list-bullet: the whole list goes - → + → * → 1. → 1) → -. */
export function cycleBullet(lines: string[], cur: Cursor): Edit | null {
  const o = new Outline(lines);
  const n = o.at(cur.line);
  if (!n || n.kind !== 'item') return null;
  const sibs = o.siblings(n) as Item[];
  const kind = (it: Item) => (it.num != null ? `1${it.delim}` : it.marker);
  const next = BULLETS[(BULLETS.indexOf(kind(sibs[0])) + 1) % BULLETS.length];
  const out = [...lines];
  for (let k = sibs.length - 1; k >= 0; k--) {
    const s = sibs[k];
    setMarker(o, out, s, next.length > 1 ? `${k + 1}${next[1]}` : next);
  }
  const d = out[cur.line].length - lines[cur.line].length;
  return { lines: out, cursor: { line: cur.line, ch: clampCh(cur.ch + d) } };
}

/** org-toggle-heading (C-c *): heading → text, item or text → heading. */
export function toggleHeading(lines: string[], cur: Cursor): Edit | null {
  const o = new Outline(lines);
  const i = cur.line;
  if (i < o.body || blank(lines[i]) || (o.node(i) == null && o.at(i)?.kind === 'item')) return null;
  const n = o.node(i);
  const s = lines[i];
  let next: string;
  if (n?.kind === 'heading') next = s.replace(HEADING, '');
  else {
    const text = n?.kind === 'item' ? s.slice(n.content) : s.trimStart();
    next = '#'.repeat(o.levelAt(i)) + ' ' + text;
  }
  const out = [...lines];
  out[i] = next;
  return { lines: out, cursor: { line: i, ch: clampCh(cur.ch + next.length - s.length) } };
}
