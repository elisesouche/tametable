// Vim bindings shared by every editor instance (the vim registry is global).
import { Vim, type CodeMirror } from '@replit/codemirror-vim';
import type { EditorView } from '@codemirror/view';
import { startLeader } from '../commands';
import { store } from '../store.svelte';
import { linkAt } from './wikilinks';
import { previewAtCursor } from './preview';
import { cycle, setupOutlineVim, toggleCheckbox } from './outline';

let follow: (target: string, heading: string | null) => void = () => {};
let save: () => void = () => {};

export function setVimHandlers(h: { follow: (target: string, heading: string | null) => void; save: () => void }) {
  follow = h.follow;
  save = h.save;
}

let done = false;
export function setupVim() {
  if (done) return;
  done = true;
  const view = (cm: CodeMirror) => (cm as unknown as { cm6: EditorView }).cm6;
  // j/k move by screen lines, like Emacs visual-line-mode with evil-respect-visual-line-mode
  // (<Down>/<Up> map to j/k). Only in normal and visual: after an operator (dj, yk…) the
  // default linewise j/k still apply, since vim matches those in the operatorPending context.
  for (const context of ['normal', 'visual']) {
    Vim.mapCommand('j', 'motion', 'moveByDisplayLines', { forward: true }, { context });
    Vim.mapCommand('k', 'motion', 'moveByDisplayLines', { forward: false }, { context });
  }
  Vim.defineAction('ttLeader', () => startLeader());
  Vim.mapCommand('<Space>', 'action', 'ttLeader', {}, { context: 'normal' });
  Vim.defineAction('ttFollow', (cm: CodeMirror) => {
    const l = linkAt(view(cm));
    if (l) follow(l.target, l.heading);
  });
  Vim.mapCommand('gd', 'action', 'ttFollow', {}, { context: 'normal' });
  // K, like Doom's lookup: preview the link under the cursor
  Vim.defineAction('ttPreview', (cm: CodeMirror) => void previewAtCursor(view(cm)));
  Vim.mapCommand('K', 'action', 'ttPreview', {}, { context: 'normal' });
  Vim.defineAction('ttBack', () => store.goBack());
  Vim.defineAction('ttForward', () => store.goForward());
  Vim.mapCommand('<C-o>', 'action', 'ttBack', {}, { context: 'normal' });
  Vim.mapCommand('<C-i>', 'action', 'ttForward', {}, { context: 'normal' });
  // TAB: org-cycle on a heading or list item, else forward in history (C-i)
  Vim.defineAction('ttTab', (cm: CodeMirror) => {
    if (!cycle(view(cm))) store.goForward();
  });
  Vim.mapCommand('<Tab>', 'action', 'ttTab', {}, { context: 'normal' });
  // RET, like Doom's +org/dwim-at-point: toggle a checkbox, follow a link, else vim's RET
  Vim.defineAction('ttReturn', (cm: CodeMirror) => {
    const v = view(cm);
    const l = linkAt(v);
    if (l) return follow(l.target, l.heading);
    if (toggleCheckbox(v)) return;
    const sel = v.moveVertically(v.state.selection.main, true);
    const line = v.state.doc.lineAt(sel.head);
    v.dispatch({ selection: { anchor: line.from + line.text.length - line.text.trimStart().length }, scrollIntoView: true });
  });
  Vim.mapCommand('<CR>', 'action', 'ttReturn', {}, { context: 'normal' });
  setupOutlineVim(view);
  Vim.defineEx('write', 'w', () => save());
  Vim.map('jk', '<Esc>', 'insert');
  syncClipboard();
}

/**
 * Like Doom (evil with select-enable-clipboard): what lands in the unnamed
 * register (y, d, c, x…) is also copied to the system clipboard. Named
 * registers ("a…"z) and the black hole ("_) stay private.
 */
function syncClipboard() {
  const rc = Vim.getRegisterController();
  const push = rc.pushText.bind(rc);
  rc.pushText = (name, operator, text, linewise, blockwise) => {
    push(name, operator, text, linewise, blockwise);
    if ((!name || name === '"' || name === '+' || name === '*') && text) {
      navigator.clipboard?.writeText(rc.unnamedRegister.toString()).catch(() => {});
    }
  };
}
