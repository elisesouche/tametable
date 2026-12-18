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
// The desktop app's webview (WebKitGTK) restricts navigator.clipboard, so there
// the Tauri clipboard plugin is used (`withGlobalTauri` injects the global).
type SysClip = { writeText(t: string): Promise<void>; readText?: () => Promise<string> };
const sysClip = (): SysClip | undefined =>
  (window as unknown as { __TAURI__?: { clipboardManager?: SysClip } }).__TAURI__?.clipboardManager ??
  navigator.clipboard;

function syncClipboard() {
  const rc = Vim.getRegisterController();
  const shared = (name?: string | null) => !name || name === '"' || name === '+' || name === '*';
  // What we last put on the system clipboard: when it still holds that, paste
  // from the register, which knows whether the text was linewise or blockwise.
  let mirrored: string | null = null;
  const push = rc.pushText.bind(rc);
  rc.pushText = (name, operator, text, linewise, blockwise) => {
    push(name, operator, text, linewise, blockwise);
    if (shared(name) && text) {
      mirrored = rc.unnamedRegister.toString();
      sysClip()?.writeText(mirrored).catch(() => {});
    }
  };
  // The other way round (evil's interprogram paste): p/P/]p/[p from the unnamed
  // register take the system clipboard when another program changed it. The
  // read is async (and may ask the browser's permission once); on refusal the
  // register is pasted. `this` is vim's action table: `continuePaste` is the
  // second half of its own `paste`, which reads "+ the same way.
  type Actions = { continuePaste(cm: CodeMirror, args: unknown, vim: unknown, text: string, reg: unknown): void };
  Vim.defineAction('paste', function (this: Actions, cm: CodeMirror, args: { registerName?: string }, vim: unknown) {
    const name = args.registerName;
    const reg = rc.getRegister(name);
    const paste = (text: string, r = reg) => this.continuePaste(cm, args, vim, text, r);
    const clipboard = sysClip();
    if (!shared(name) || !clipboard?.readText) return paste(reg.toString());
    clipboard.readText().then(
      (clip) => {
        const unnamed = rc.unnamedRegister;
        if (clip && clip !== mirrored && clip !== unnamed.toString()) {
          // Text from elsewhere: linewise when it ends a line, as in Vim.
          mirrored = clip;
          unnamed.setText(clip, clip.endsWith('\n'), false);
        }
        // "+p always means the clipboard, even after a named yank changed "".
        if ((name === '+' || name === '*') && clip && clip !== unnamed.toString()) {
          reg.setText(clip, clip.endsWith('\n'), false);
          return paste(clip);
        }
        paste(unnamed.toString(), unnamed);
      },
      () => paste(reg.toString()),
    );
  });
}
