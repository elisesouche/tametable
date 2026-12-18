// Org-mode style outline editing in CodeMirror: folding (TAB / S-TAB cycles,
// vim z-commands), structure motions (gh gj gk gl, ]h [h) and structure
// editing (M-h/j/k/l, C-RET…). The structure logic is in ../outline.ts; this
// file maps it onto editor state, folds and keys.
import { completionStatus } from '@codemirror/autocomplete';
import { type EditorState, type Extension, Prec } from '@codemirror/state';
import { EditorView, keymap } from '@codemirror/view';
import { codeFolding, foldEffect, foldedRanges, unfoldEffect } from '@codemirror/language';
import { getCM, Vim, type CodeMirror } from '@replit/codemirror-vim';
import * as ol from '../outline';
import type { Cursor, Edit, Node } from '../outline';
import { store } from '../store.svelte';

interface Range {
  from: number;
  to: number;
}

const outline = (s: EditorState) => new ol.Outline(s.doc.toString().split('\n'));

function cursorOf(s: EditorState): Cursor {
  const head = s.selection.main.head;
  const l = s.doc.lineAt(head);
  return { line: l.number - 1, ch: head - l.from };
}

const lineStart = (s: EditorState, i: number) => {
  const l = s.doc.line(i + 1);
  return l.from + (l.text.length - l.text.trimStart().length);
};

/** Document range hidden when `n` is folded: from the end of its first line to the end of its subtree. */
function rangeOf(s: EditorState, o: ol.Outline, n: Node): Range | null {
  const r = o.foldRange(n);
  return r && { from: s.doc.line(r[0] + 1).to, to: s.doc.line(r[1] + 1).to };
}

function foldAt(s: EditorState, from: number): Range | null {
  let found: Range | null = null;
  foldedRanges(s).between(from, from, (a, b) => {
    if (a === from) found = { from: a, to: b };
  });
  return found;
}

function foldsIn(s: EditorState, from: number, to: number): Range[] {
  const out: Range[] = [];
  foldedRanges(s).between(from, to, (a, b) => {
    if (a >= from && b <= to) out.push({ from: a, to: b });
  });
  return out;
}

/** Unfold, then fold, in one transaction; the cursor moves out of anything newly hidden. */
function refold(view: EditorView, unfold: Range[], fold: Range[]) {
  const s = view.state;
  fold.sort((a, b) => a.from - b.from);
  let head = s.selection.main.head;
  for (const r of fold) if (head > r.from && head <= r.to) head = s.doc.lineAt(r.from).from;
  view.dispatch({
    effects: [...unfold.map((r) => unfoldEffect.of(r)), ...fold.map((r) => foldEffect.of(r))],
    selection: head === s.selection.main.head ? undefined : { anchor: head },
  });
}

// ------------------------------------------------------------ fold persistence

/** Folds are remembered by the text of the line that carries them, so they survive edits and reloads. */
function nodeKey(o: ol.Outline, n: Node) {
  return n.kind === 'heading' ? `h:${n.text}` : `i:${o.lines[n.line].slice(n.content)}`;
}

export function foldKeys(s: EditorState): string[] {
  const o = outline(s);
  const keys: string[] = [];
  foldedRanges(s).between(0, s.doc.length, (a) => {
    const n = o.node(s.doc.lineAt(a).number - 1);
    if (n) keys.push(nodeKey(o, n));
  });
  return keys;
}

/** Fold the nodes whose key is in `keys` (only those starting on lines `from`..`to`, if given). */
export function restoreFolds(view: EditorView, keys: Iterable<string>, from = 0, to = Infinity) {
  const want = new Set(keys);
  if (!want.size) return;
  const s = view.state;
  const o = outline(s);
  const fold: Range[] = [];
  for (let i = Math.max(from, o.body); i < Math.min(to + 1, o.length); i++) {
    const n = o.node(i);
    const r = n && want.has(nodeKey(o, n)) ? rangeOf(s, o, n) : null;
    if (r && !foldAt(s, r.from)) fold.push(r);
  }
  if (fold.length) refold(view, [], fold);
}

// ------------------------------------------------------------ editing

/** Apply a structure edit as one minimal change; folds it touches are re-applied afterwards. */
function apply(view: EditorView, edit: Edit | null): boolean {
  if (!edit) return false;
  const s = view.state;
  const old = s.doc.toString();
  const text = edit.lines.join('\n');
  let a = 0;
  while (a < old.length && a < text.length && old[a] === text[a]) a++;
  let b = 0;
  while (b < old.length - a && b < text.length - a && old[old.length - 1 - b] === text[text.length - 1 - b]) b++;
  const to = old.length - b;
  const insert = text.slice(a, text.length - b);

  const touched = foldsIn(s, 0, s.doc.length).filter((r) => r.from <= to && r.to >= a);
  const o = outline(s);
  const keys = touched.map((r) => o.node(s.doc.lineAt(r.from).number - 1)).filter((n) => !!n).map((n) => nodeKey(o, n!));
  if (touched.length) view.dispatch({ effects: touched.map((r) => unfoldEffect.of(r)) });

  let anchor = 0;
  for (let i = 0; i < edit.cursor.line; i++) anchor += edit.lines[i].length + 1;
  anchor += Math.min(edit.cursor.ch, edit.lines[edit.cursor.line]?.length ?? 0);
  view.dispatch({
    changes: { from: a, to, insert },
    selection: { anchor },
    scrollIntoView: true,
    userEvent: 'input.outline',
  });
  if (keys.length) {
    const doc = view.state.doc;
    restoreFolds(view, keys, doc.lineAt(a).number - 1, doc.lineAt(a + insert.length).number - 1);
  }
  return true;
}

const edit = (f: (lines: string[], cur: Cursor) => Edit | null) => (view: EditorView) => {
  const s = view.state;
  return apply(view, f(s.doc.toString().split('\n'), cursorOf(s)));
};

export const promote = edit((l, c) => ol.shiftLevel(l, c, -1));
export const demote = edit((l, c) => ol.shiftLevel(l, c, 1));
export const promoteTree = edit((l, c) => ol.shiftLevel(l, c, -1, true));
export const demoteTree = edit((l, c) => ol.shiftLevel(l, c, 1, true));
export const moveUp = edit((l, c) => ol.moveNode(l, c, -1));
export const moveDown = edit((l, c) => ol.moveNode(l, c, 1));
export const insertBelow = edit((l, c) => ol.insertSibling(l, c, 1));
export const insertAbove = edit((l, c) => ol.insertSibling(l, c, -1));
export const toggleCheckbox = edit((l, c) => ol.toggleCheckbox(l, c));
export const addOrToggleCheckbox = edit((l, c) => ol.toggleCheckbox(l, c, true));
export const cycleBullet = edit(ol.cycleBullet);
export const toggleHeading = edit(ol.toggleHeading);

// ------------------------------------------------------------ folding

/**
 * org-cycle (TAB) on the heading or item under the cursor: FOLDED → CHILDREN
 * → SUBTREE → FOLDED. False when the cursor line is neither.
 */
export function cycle(view: EditorView): boolean {
  const s = view.state;
  const o = outline(s);
  const n = o.node(cursorOf(s).line);
  if (!n) return false;
  const r = rangeOf(s, o, n);
  if (!r) return true; // empty entry
  const inside = foldsIn(s, r.from, r.to);
  const kids = o.children(n).map((k) => rangeOf(s, o, k)).filter((k): k is Range => !!k);
  if (foldAt(s, r.from)) refold(view, inside, kids); // → CHILDREN (SUBTREE when no child to fold)
  else if (kids.length && kids.every((k) => foldAt(s, k.from))) refold(view, inside, []); // → SUBTREE
  else refold(view, inside, [r]); // → FOLDED
  return true;
}

const globalState = new WeakMap<EditorView, 'overview' | 'contents' | 'all'>();

/** org-global-cycle (S-TAB): OVERVIEW (top headings) → CONTENTS (all headings) → SHOW ALL. */
export function cycleGlobal(view: EditorView): boolean {
  const s = view.state;
  const o = outline(s);
  const hs = o.headings();
  const all = foldsIn(s, 0, s.doc.length);
  const prev = all.length ? globalState.get(view) : undefined;
  if (prev === 'overview') {
    const bodies = hs.map((h) => {
      const e = o.bodyEnd(h);
      return e > h.line ? { from: s.doc.line(h.line + 1).to, to: s.doc.line(e + 1).to } : null;
    });
    refold(view, all, bodies.filter((r): r is Range => !!r));
    globalState.set(view, 'contents');
  } else if (prev === 'contents') {
    refold(view, all, []);
    globalState.set(view, 'all');
  } else {
    const top = Math.min(...hs.map((h) => h.level));
    const ranges = hs.filter((h) => h.level === top).map((h) => rangeOf(s, o, h));
    refold(view, all, ranges.filter((r): r is Range => !!r));
    globalState.set(view, 'overview');
  }
  return true;
}

/** The innermost foldable node around the cursor (vim's "fold under the cursor"). */
function foldableAt(o: ol.Outline, line: number): Node | null {
  let n = o.at(line);
  while (n && !o.foldRange(n)) n = o.parent(n);
  return n;
}

/** zc: fold the node around the cursor; on a folded line, its parent. */
export function close(view: EditorView) {
  const s = view.state;
  const o = outline(s);
  let n = foldableAt(o, cursorOf(s).line);
  if (n && foldAt(s, rangeOf(s, o, n)!.from)) n = o.parent(n);
  const r = n && rangeOf(s, o, n);
  if (r) refold(view, [], [r]);
  return true;
}

/** zo (and with `deep`, zO): unfold the fold on the cursor line. */
export function open(view: EditorView, deep = false) {
  const s = view.state;
  const o = outline(s);
  const n = foldableAt(o, cursorOf(s).line);
  const r = n && rangeOf(s, o, n);
  if (!r) return true;
  const own = foldAt(s, r.from);
  refold(view, deep ? foldsIn(s, r.from, r.to) : own ? [own] : [], []);
  return true;
}

/** za */
export function toggle(view: EditorView) {
  const s = view.state;
  const o = outline(s);
  const n = foldableAt(o, cursorOf(s).line);
  const r = n && rangeOf(s, o, n);
  if (!r) return true;
  const own = foldAt(s, r.from);
  refold(view, own ? [own] : [], own ? [] : [r]);
  return true;
}

/** zR */
export function openAll(view: EditorView) {
  refold(view, foldsIn(view.state, 0, view.state.doc.length), []);
  globalState.set(view, 'all');
  return true;
}

/** zM: fold every heading (nested, so opening one shows its sub-headings folded). */
export function closeAll(view: EditorView) {
  const s = view.state;
  const o = outline(s);
  const ranges = o.headings().map((h) => rangeOf(s, o, h)).filter((r): r is Range => !!r && !foldAt(s, r.from));
  refold(view, [], ranges);
  return true;
}

// ------------------------------------------------------------ motions

/** Put the cursor at the start of line `i` (folds hiding it open by themselves). */
function goLine(view: EditorView, i: number | null | undefined) {
  if (i == null) return;
  const anchor = lineStart(view.state, i);
  view.dispatch({ selection: { anchor }, effects: EditorView.scrollIntoView(anchor, { y: 'nearest' }) });
}

/** A line hidden in a fold (its first line, which carries the fold, stays visible). */
function hidden(s: EditorState, i: number) {
  const pos = s.doc.line(i + 1).from;
  let h = false;
  foldedRanges(s).between(pos, pos, (a, b) => {
    if (a < pos && b >= pos) h = true;
  });
  return h;
}

/** org-forward/backward-heading-same-level for headings, the same for list items (gj / gk). */
export function sibling(view: EditorView, dir: -1 | 1) {
  const s = view.state;
  const o = outline(s);
  const line = cursorOf(s).line;
  const n = o.at(line);
  if (!n) return moveVisual(view, dir);
  if (dir < 0 && n.line !== line) return goLine(view, n.line); // to the start of this element first
  goLine(view, (dir > 0 ? o.next(n) : o.prev(n))?.line);
}

function moveVisual(view: EditorView, dir: -1 | 1) {
  const sel = view.moveVertically(view.state.selection.main, dir > 0);
  view.dispatch({ selection: sel, scrollIntoView: true });
}

/** org-up-element (gh): to the heading or item this line belongs to, then to its parent. */
export function up(view: EditorView) {
  const s = view.state;
  const o = outline(s);
  const line = cursorOf(s).line;
  const n = o.at(line);
  if (!n) return;
  goLine(view, n.line !== line ? n.line : o.parent(n)?.line);
}

/** org-down-element (gl): into the first heading or item inside this one. */
export function down(view: EditorView) {
  const s = view.state;
  const o = outline(s);
  const n = o.at(cursorOf(s).line);
  if (!n) return;
  const end = o.end(n);
  for (let i = n.line + 1; i <= end; i++) {
    const c = o.node(i);
    if (c && (n.kind === 'heading' || c.kind === 'item')) return goLine(view, i);
  }
}

/** outline-next/previous-visible-heading (]h / [h). */
export function heading(view: EditorView, dir: -1 | 1) {
  const s = view.state;
  const o = outline(s);
  for (let i = Math.max(cursorOf(s).line + dir, o.body); i >= o.body && i < o.length; i += dir) {
    if (o.heading(i) && !hidden(s, i)) return goLine(view, i);
  }
}

/** Jump to a heading of the open record, picked in the finder (Doom's SPC s i, imenu). */
export function jumpToHeading(view: EditorView) {
  const s = view.state;
  const o = outline(s);
  const path: string[] = [];
  const items = o.headings().map((h) => {
    path.length = h.level - 1;
    const hint = path.filter(Boolean).join(' › ');
    path[h.level - 1] = h.text;
    return {
      label: h.text || '(untitled)',
      hint,
      run: () => {
        goLine(view, h.line);
        view.dispatch({ effects: EditorView.scrollIntoView(view.state.selection.main.head, { y: 'start', yMargin: 40 }) });
        view.focus();
      },
    };
  });
  if (!items.length) return store.notify('No heading in this record');
  store.pick('Jump to heading', items);
}

// ------------------------------------------------------------ keys

const insertMode = (view: EditorView) => !!getCM(view)?.state.vim?.insertMode;

/** After inserting a sibling from normal mode, type its text like Doom does: insert mode at the end. */
function thenInsert(view: EditorView, done: boolean) {
  const cm = getCM(view);
  if (done && cm && !insertMode(view)) queueMicrotask(() => Vim.handleKey(cm, 'A', 'mapping'));
  return done;
}

/** Bindings for insert mode (and any mode the vim layer leaves alone). Normal mode goes through vim (setupOutlineVim). */
const keys = keymap.of([
  { key: 'Alt-h', run: promote },
  { key: 'Alt-l', run: demote },
  { key: 'Alt-H', run: promoteTree },
  { key: 'Alt-L', run: demoteTree },
  { key: 'Alt-k', run: moveUp },
  { key: 'Alt-j', run: moveDown },
  { key: 'Alt-K', run: moveUp },
  { key: 'Alt-J', run: moveDown },
  { key: 'Mod-Enter', run: (v) => thenInsert(v, insertBelow(v)) },
  { key: 'Alt-Enter', run: (v) => thenInsert(v, insertBelow(v)) },
  { key: 'Mod-Shift-Enter', run: (v) => thenInsert(v, insertAbove(v)) },
  { key: 'Alt-Shift-Enter', run: (v) => thenInsert(v, insertAbove(v)) },
  // in insert mode, TAB / S-TAB on a list item indent and outdent it (unless TAB accepts a completion)
  // ('pending' is a query running after a keystroke, with no popup yet: TAB is still ours)
  { key: 'Tab', run: (v) => insertMode(v) && completionStatus(v.state) !== 'active' && onItem(v.state) && demote(v) },
  { key: 'Shift-Tab', run: (v) => insertMode(v) && onItem(v.state) && promote(v) },
]);

function onItem(s: EditorState) {
  return outline(s).item(cursorOf(s).line) != null;
}

export function outlineExtensions(): Extension {
  return [
    codeFolding({
      placeholderDOM(_view, onclick) {
        const el = document.createElement('span');
        el.className = 'cm-foldPlaceholder';
        el.textContent = '…';
        el.title = 'Unfold';
        el.onclick = onclick;
        return el;
      },
    }),
    Prec.highest(keys),
  ];
}

let defined = false;
/** Normal-mode vim bindings (Doom's evil-org). The vim registry is global: called once. */
export function setupOutlineVim(viewOf: (cm: CodeMirror) => EditorView) {
  if (defined) return;
  defined = true;
  const bind = (keys: string, name: string, run: (v: EditorView) => unknown) => {
    Vim.defineAction(name, (cm: CodeMirror) => void run(viewOf(cm)));
    Vim.mapCommand(keys, 'action', name, {}, { context: 'normal' });
  };
  bind('<S-Tab>', 'olCycleGlobal', cycleGlobal);
  bind('za', 'olToggle', toggle);
  bind('zc', 'olClose', close);
  bind('zo', 'olOpen', (v) => open(v));
  bind('zO', 'olOpenDeep', (v) => open(v, true));
  bind('zR', 'olOpenAll', openAll);
  bind('zM', 'olCloseAll', closeAll);
  bind('gj', 'olNext', (v) => sibling(v, 1));
  bind('gk', 'olPrev', (v) => sibling(v, -1));
  bind('gh', 'olUp', up);
  bind('gl', 'olDown', down);
  bind(']h', 'olNextHeading', (v) => heading(v, 1));
  bind('[h', 'olPrevHeading', (v) => heading(v, -1));
  bind('<A-h>', 'olPromote', promote);
  bind('<A-l>', 'olDemote', demote);
  bind('<A-S-H>', 'olPromoteTree', promoteTree);
  bind('<A-S-L>', 'olDemoteTree', demoteTree);
  bind('<A-k>', 'olMoveUp', moveUp);
  bind('<A-j>', 'olMoveDown', moveDown);
  bind('<A-S-K>', 'olMoveUp2', moveUp);
  bind('<A-S-J>', 'olMoveDown2', moveDown);
  bind('<C-CR>', 'olInsertBelow', (v) => thenInsert(v, insertBelow(v)));
  bind('<A-CR>', 'olInsertBelow2', (v) => thenInsert(v, insertBelow(v)));
  bind('<C-S-CR>', 'olInsertAbove', (v) => thenInsert(v, insertAbove(v)));
  bind('<A-S-CR>', 'olInsertAbove2', (v) => thenInsert(v, insertAbove(v)));
}

// ------------------------------------------------------------ leader commands

let active: EditorView | null = null;

/** The editor the leader commands act on (Editor.svelte registers its view). */
export function setOutlineView(v: EditorView | null) {
  active = v;
}

/** Run an outline command on the editor from the leader / M-x, then give it focus back. */
export function onEditor(f: (v: EditorView) => unknown, refocus = true) {
  return () => {
    if (!active || !store.current) return store.notify('Open a record first');
    f(active);
    if (refocus) active.focus();
  };
}
