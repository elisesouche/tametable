<script lang="ts">
  import { onMount, untrack } from 'svelte';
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
  import { lineOfPage, pageAt, parseBookDocId } from '../lib/bookdoc';
  import { bookTarget, dirname, isImage, relpath, resolve } from '../lib/links';
  import { store } from '../lib/store.svelte';
  import type { BookDoc, PageMark } from '../lib/types';
  import { refreshLinks, wikilinks } from '../lib/cm/wikilinks';
  import { linkPreview } from '../lib/cm/preview';
  import { decor } from '../lib/cm/decor';
  import { pageMarkers } from '../lib/cm/pages';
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
  /** Where the cursor was in each book section, to come back to it. */
  const bookHeads = new Map<string, number>();
  /** Page starts of the open book section, null when a record is open. */
  let bookPages: PageMark[] | null = null;

  function follow(target: string, heading: string | null = null) {
    const book = bookTarget(target);
    if (book !== null) return store.openBook(book, heading);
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
      if (u.selectionSet && bookPages) {
        const line = u.state.doc.lineAt(u.state.selection.main.head).number - 1;
        store.bookPage = pageAt(bookPages, line)?.loc ?? null;
      }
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

  /** A book section is shown like a record, but nothing can change it. */
  function bookExtensions(doc: BookDoc) {
    const offset = store.books.get(doc.book)?.page_offset ?? 0;
    return [
      ...extensions,
      EditorState.readOnly.of(true),
      EditorState.transactionFilter.of((tr) => (tr.docChanged ? [] : tr)),
      pageMarkers(doc.pages, offset),
    ];
  }

  function setDoc(text: string, keepCursor = false, folded: string[] = [], exts = extensions, at = 0) {
    const head = keepCursor ? Math.min(view.state.selection.main.head, text.length) : Math.min(at, text.length);
    if (keepCursor) folded = foldKeys(view.state);
    const hadFocus = view.hasFocus;
    view.setState(EditorState.create({ doc: text, extensions: exts, selection: { anchor: head } }));
    restoreFolds(view, folded);
    if (hadFocus) view.focus();
  }

  async function load(id: string) {
    if (dirty) await save();
    const section = parseBookDocId(id);
    if (section) return loadBook(id, section.book, section.slug);
    try {
      const { record, text } = await api.record(id);
      if (store.current !== id) return;
      if (loadedId) {
        folds.set(loadedId, foldKeys(view.state));
        if (bookPages) bookHeads.set(loadedId, view.state.selection.main.head);
      }
      loadedId = id;
      recordPath = record.path;
      baseHash = record.hash;
      dirty = false;
      conflict = null;
      store.currentRecord = record;
      store.bookDoc = null;
      store.bookPage = null;
      bookPages = null;
      setDoc(text, false, folds.get(id));
    } catch (e) {
      store.notify(`Cannot open ${id}: ${(e as Error).message}`);
    }
  }

  /** A section of a book, composed by the server: read-only, with its pages marked. */
  async function loadBook(id: string, book: string, slug: string) {
    try {
      let doc = store.bookCache.get(id);
      if (!doc) {
        doc = await api.bookDoc({ book, section: slug });
        store.bookCache.set(id, doc);
      }
      if (store.current !== id) return;
      if (loadedId) {
        folds.set(loadedId, foldKeys(view.state));
        if (bookPages) bookHeads.set(loadedId, view.state.selection.main.head);
      }
      loadedId = id;
      recordPath = '';
      baseHash = null;
      dirty = false;
      conflict = null;
      store.currentRecord = null;
      store.bookDoc = doc;
      bookPages = doc.pages;
      const back = bookHeads.get(id) ?? 0;
      setDoc(doc.text, false, folds.get(id), bookExtensions(doc), back);
      const line = view.state.doc.lineAt(view.state.selection.main.head).number - 1;
      store.bookPage = pageAt(doc.pages, line)?.loc ?? null;
      if (back) view.dispatch({ effects: EditorView.scrollIntoView(back, { y: 'start', yMargin: 8 }) });
      applyGoto();
    } catch (e) {
      store.notify(`Cannot open ${id}: ${(e as Error).message}`);
    }
  }

  /** Put the cursor on the page a citation or a search hit asked for. */
  function applyGoto() {
    const g = store.bookGoto;
    if (!g || g.id !== loadedId || !bookPages || !g.loc) return;
    const line = lineOfPage(bookPages, g.loc);
    if (line === null) return;
    const pos = view.state.doc.line(Math.min(line + 1, view.state.doc.lines)).from;
    view.dispatch({ selection: { anchor: pos }, effects: EditorView.scrollIntoView(pos, { y: 'start', yMargin: 8 }) });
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

  // a citation or a search hit asks for a page of the section already open
  $effect(() => {
    if (store.bookGoto && view) untrack(applyGoto);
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
