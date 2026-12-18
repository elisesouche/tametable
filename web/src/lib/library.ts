// Library commands shared by the leader keys and the Library tab: searching
// the books, finding a section, citations, the external viewer.
import { api, ApiError } from './api';
import { citation, locLabel, markRanges } from './links';
import { store, type PaletteItem } from './store.svelte';
import type { Hit } from './types';

const KIND_LABELS: Record<string, string> = { rules: 'Rules', lore: 'Lore', scenario: 'Scenarios', aid: 'Aids' };

export function kindLabel(kind: string) {
  return KIND_LABELS[kind] ?? kind;
}

function hitItem(h: Hit): PaletteItem {
  return {
    label: `${h.book_title} · ${h.label}`,
    hint: kindLabel(h.kind),
    detailHtml: markRanges(h.snippet, h.highlights),
    run: () => store.openBook(h.book, h.loc || null),
  };
}

/** No library: say how to get one instead of opening an empty finder. */
function needLibrary(): boolean {
  if (store.library) return true;
  store.notify('This vault has no library: set `library = "…/library.toml"` in .tametable/config.toml');
  return false;
}

/** Full-text search over the books (`SPC s r`), or one book. */
export function searchLibrary(book?: string, initial = '') {
  if (!needLibrary()) return;
  const b = book ? store.books.get(book) : undefined;
  store.search(
    b ? `Search ${b.title}` : 'Search the library',
    async (q) => (await api.searchBooks(q, { book, limit: 40 })).map(hitItem),
    initial,
  );
}

/** Pick a section of any book (or of `book`) and open it in the editor (`SPC f b`). */
export function findSection(book?: string) {
  if (!needLibrary()) return;
  const sections = store.bookDocs.filter((s) => !book || s.book === book);
  if (!sections.length) {
    return store.notify('No sections yet: open the Library tab and press i to index the books');
  }
  store.pick(
    book ? `Sections of ${store.books.get(book)?.title ?? book}` : 'Open a book section',
    sections.map((s) => {
      const b = store.books.get(s.book);
      return {
        label: s.title,
        hint: [b?.title ?? s.book, ...s.path, locLabel(s.first_loc, b?.page_offset ?? 0)].join(' › '),
        search: [s.book, ...s.path].join(' '),
        run: () => store.openSection(s.book, s.slug),
      };
    }),
  );
}

/** Copy a `[[book:…#…]]` citation, to paste in a record. */
export async function copyCitation(book: string, loc: string) {
  const c = citation(book, loc);
  try {
    const tauri = (window as unknown as { __TAURI__?: { clipboardManager?: { writeText(t: string): Promise<void> } } }).__TAURI__;
    await (tauri?.clipboardManager ?? navigator.clipboard).writeText(c);
    const b = store.books.get(book);
    store.notify(`Copied ${c}${b ? ` (${b.title} ${locLabel(loc, b.page_offset)})` : ''}`);
  } catch {
    store.notify(c);
  }
}

/** Show a book's PDF in the system's viewer, at the PDF page `loc`. */
export async function openExternal(book: string, loc: string | null) {
  const b = store.books.get(book);
  if (!b?.pdf) return store.notify(`${b?.title ?? book} is not a PDF: nothing to open outside`);
  try {
    const r = await api.openBookExternal(book, loc);
    store.notify(`Opened ${b.title} in ${r.viewer}, PDF page ${r.page}`);
  } catch (e) {
    store.notify(e instanceof ApiError ? e.message : String(e));
  }
}

/** Where the editor is in a book: the book, and the page under the cursor (else the section's first). */
export function bookPosition(): { book: string; loc: string } | null {
  const d = store.bookDoc;
  if (!d || store.current === null || !store.isBookDoc(store.current)) return null;
  return { book: d.book, loc: store.bookPage ?? d.section.first_loc };
}

/** The next (+1) or previous (-1) section of the open book. */
export function stepSection(delta: 1 | -1) {
  const d = store.bookDoc;
  if (!d) return store.notify('Open a book section first');
  const to = delta > 0 ? d.next : d.prev;
  if (!to) return store.notify(delta > 0 ? 'Last section of the book' : 'First section of the book');
  store.openSection(d.book, to.slug);
}
