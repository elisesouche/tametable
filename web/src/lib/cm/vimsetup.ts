// Vim bindings shared by every editor instance (the vim registry is global).
import { Vim, type CodeMirror } from '@replit/codemirror-vim';
import type { EditorView } from '@codemirror/view';
import { startLeader } from '../commands';
import { store } from '../store.svelte';
import { linkAt } from './wikilinks';

let follow: (target: string) => void = () => {};
let save: () => void = () => {};

export function setVimHandlers(h: { follow: (target: string) => void; save: () => void }) {
  follow = h.follow;
  save = h.save;
}

let done = false;
export function setupVim() {
  if (done) return;
  done = true;
  const view = (cm: CodeMirror) => (cm as unknown as { cm6: EditorView }).cm6;
  Vim.defineAction('ttLeader', () => startLeader());
  Vim.mapCommand('<Space>', 'action', 'ttLeader', {}, { context: 'normal' });
  Vim.defineAction('ttFollow', (cm: CodeMirror) => {
    const l = linkAt(view(cm));
    if (l) follow(l.target);
  });
  Vim.mapCommand('gd', 'action', 'ttFollow', {}, { context: 'normal' });
  Vim.defineAction('ttBack', () => store.goBack());
  Vim.defineAction('ttForward', () => store.goForward());
  Vim.mapCommand('<C-o>', 'action', 'ttBack', {}, { context: 'normal' });
  Vim.mapCommand('<C-i>', 'action', 'ttForward', {}, { context: 'normal' });
  Vim.mapCommand('<Tab>', 'action', 'ttForward', {}, { context: 'normal' });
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
