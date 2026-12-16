<script lang="ts">
  import { onMount } from 'svelte';
  import { EditorState } from '@codemirror/state';
  import {
    crosshairCursor, drawSelection, dropCursor, EditorView, highlightSpecialChars, keymap, rectangularSelection,
  } from '@codemirror/view';
  import { bracketMatching } from '@codemirror/language';
  import { defaultKeymap, history, historyKeymap } from '@codemirror/commands';
  import { markdown, markdownLanguage } from '@codemirror/lang-markdown';
  import { vim } from '@replit/codemirror-vim';
  import { api, ApiError } from '../lib/api';
  import { createLinkTarget } from '../lib/commands';
  import { bookTarget, dirname, isImage, relpath, resolve } from '../lib/links';
  import { store } from '../lib/store.svelte';
  import { refreshLinks, wikilinks } from '../lib/cm/wikilinks';
  import { linkPreview } from '../lib/cm/preview';
  import { decor } from '../lib/cm/decor';
  import { tables } from '../lib/cm/tables';
  import { highlight, theme } from '../lib/cm/theme';
  import { setVimHandlers, setupVim } from '../lib/cm/vimsetup';
  import { foldKeys, outlineExtensions, restoreFolds, setOutlineView } from '../lib/cm/outline';

  let host: HTMLDivElement;
  let view: EditorView;
  let loadedId: string | null = null;
  let recordPath = '';
  let baseHash: string | null = null;
  let dirty = $state(false);
  let saving = false;
  let conflict = $state<{ text: string; hash: string } | null>(null);
  let timer: ReturnType<typeof setTimeout> | undefined;
  /** Folded headings and items per record, restored when the record is opened again. */
  const folds = new Map<string, string[]>();

  function follow(target: string, heading: string | null = null) {
    const book = bookTarget(target);
    if (book !== null) return store.openBook(book, heading, false);
    const r = resolve(target, store.byId);
    if (r) store.open(r.id);
    else createLinkTarget(target);
  }

  async function upload(files: FileList, at: number) {
    if (!loadedId) return;
    let insert = '';
    for (const f of Array.from(files)) {
      try {
        const { path } = await api.attach(loadedId, f);
        const rel = relpath(dirname(recordPath), path);
        const name = path.split('/').pop()!;
        insert += isImage(path) ? `![](<${rel}>)\n` : `[${name}](<${rel}>)\n`;
      } catch (e) {
        store.notify(`Upload failed: ${(e as Error).message}`);
      }
    }
    if (insert) view.dispatch({ changes: { from: at, insert } });
  }

  const extensions = [
    vim(),
    history(),
    keymap.of([...defaultKeymap, ...historyKeymap]),
    EditorView.lineWrapping,
    // the vim plugin hides the native selection: it relies on drawSelection
    drawSelection(),
    dropCursor(),
    highlightSpecialChars(),
    rectangularSelection(),
    crosshairCursor(),
    bracketMatching(),
    outlineExtensions(), // org-style folding and structure editing; before markdown's Enter keymap
    markdown({ base: markdownLanguage }), // GFM: tables, task lists, ~~strike~~
    highlight,
    theme,
    wikilinks({ records: () => store.byId, books: () => store.books, follow }),
    tables({ records: () => store.byId, books: () => store.books, follow }),
    linkPreview(),
    decor(() => dirname(recordPath)),
    EditorView.updateListener.of((u) => {
      if (u.docChanged && loadedId) {
        dirty = true;
        clearTimeout(timer);
        timer = setTimeout(save, 700);
      }
      if (u.focusChanged && u.view.hasFocus) store.focused = 'editor';
    }),
    EditorView.domEventHandlers({
      paste(e, v) {
        if (!e.clipboardData?.files.length) return false;
        e.preventDefault();
        upload(e.clipboardData.files, v.state.selection.main.head);
        return true;
      },
      drop(e, v) {
        if (!e.dataTransfer?.files.length) return false;
        e.preventDefault();
        const pos = v.posAtCoords({ x: e.clientX, y: e.clientY }) ?? v.state.doc.length;
        upload(e.dataTransfer.files, v.state.doc.lineAt(pos).from);
        return true;
      },
    }),
  ];

  function setDoc(text: string, keepCursor = false, folded: string[] = []) {
    const head = keepCursor ? Math.min(view.state.selection.main.head, text.length) : 0;
    if (keepCursor) folded = foldKeys(view.state);
    const hadFocus = view.hasFocus;
    view.setState(EditorState.create({ doc: text, extensions, selection: { anchor: head } }));
    restoreFolds(view, folded);
    if (hadFocus) view.focus();
  }

  async function load(id: string) {
    if (dirty) await save();
    try {
      const { record, text } = await api.record(id);
      if (store.current !== id) return;
      if (loadedId) folds.set(loadedId, foldKeys(view.state));
      loadedId = id;
      recordPath = record.path;
      baseHash = record.hash;
      dirty = false;
      conflict = null;
      store.currentRecord = record;
      setDoc(text, false, folds.get(id));
    } catch (e) {
      store.notify(`Cannot open ${id}: ${(e as Error).message}`);
    }
  }

  async function save() {
    clearTimeout(timer);
    if (!loadedId || !dirty || saving || conflict) return;
    saving = true;
    const id = loadedId;
    const text = view.state.doc.toString();
    try {
      const r = await api.save(id, text, baseHash);
      if (loadedId === id) {
        baseHash = r.hash;
        if (view.state.doc.toString() === text) dirty = false;
        store.currentRecord = r.record;
      }
    } catch (e) {
      if (e instanceof ApiError && e.body?.conflict) conflict = { text: e.body.text, hash: e.body.hash };
      else store.notify(`Save failed: ${(e as Error).message}`);
    } finally {
      saving = false;
    }
    if (dirty && !conflict && loadedId === id) timer = setTimeout(save, 700);
  }

  function keepMine() {
    if (!conflict) return;
    baseHash = conflict.hash;
    conflict = null;
    dirty = true;
    save();
  }

  function takeTheirs() {
    if (!conflict) return;
    baseHash = conflict.hash;
    setDoc(conflict.text, true);
    dirty = false;
    conflict = null;
  }

  $effect(() => {
    const id = store.current;
    if (view && id && id !== loadedId) load(id);
  });

  $effect(() => {
    store.records; // relabel links when titles change
    store.books;
    view?.dispatch({ effects: refreshLinks.of(null) });
  });

  onMount(() => {
    setupVim();
    setVimHandlers({ follow, save });
    view = new EditorView({ parent: host, state: EditorState.create({ doc: '', extensions }) });
    setOutlineView(view);
    store.focusers.editor = () => view.focus();
    if (store.current) load(store.current);
    const off = store.onChange(async (changed) => {
      if (!loadedId || !changed.includes(loadedId)) return;
      const id = loadedId;
      const { record, text } = await api.record(id);
      if (loadedId !== id || record.hash === baseHash) return;
      if (!dirty) {
        baseHash = record.hash;
        store.currentRecord = record;
        setDoc(text, true);
      } else {
        conflict = { text, hash: record.hash };
      }
    });
    const beforeUnload = (e: BeforeUnloadEvent) => {
      if (dirty) e.preventDefault();
    };
    window.addEventListener('beforeunload', beforeUnload);
    return () => {
      off();
      setOutlineView(null);
      window.removeEventListener('beforeunload', beforeUnload);
      view.destroy();
    };
  });
</script>

{#if conflict}
  <div class="conflict">
    <span>This record changed on disk while you were editing.</span>
    <button onclick={takeTheirs}>Take the disk version</button>
    <button onclick={keepMine}>Keep mine (overwrite)</button>
  </div>
{/if}
<div class="host" bind:this={host}></div>
{#if dirty}<div class="dirty" title="Unsaved changes">●</div>{/if}

<style>
  .host { flex: 1; min-height: 0; overflow: hidden; }
  .host :global(.cm-editor) { height: 100%; }
  .conflict {
    display: flex; gap: .75rem; align-items: center; padding: .4rem .75rem;
    background: var(--warn-bg); color: var(--fg); border-bottom: 1px solid var(--warn);
  }
  .dirty { position: absolute; top: .4rem; right: .6rem; color: var(--warn); font-size: .7rem; }
</style>
