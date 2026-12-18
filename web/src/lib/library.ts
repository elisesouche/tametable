// Library commands shared by the leader keys and the Library tab: searching
// the books, finding one, the glossary, citations.
import { api, ApiError } from './api';
import { citation, locLabel, markRanges } from './links';
import { store, type PaletteItem } from './store.svelte';
import type { Hit } from './types';

const KIND_LABELS: Record<string, string> = { rules: 'Rules', lore: 'Lore', scenario: 'Scenarios', aid: 'Aids' };

export function kindLabel(kind: string) {
  return KIND_LABELS[kind] ?? kind;
}

function hitItem(h: Hit): PaletteItem {
  const where = `${h.book_title} · ${h.label}`;
  const run = () => store.openBook(h.book, h.loc || null);
  const detailHtml = markRanges(h.snippet, h.highlights);
  switch (h.doctype) {
    case 'section':
      return { label: h.title, hint: `section · ${where}`, detailHtml, run };
    case 'entity':
      return { label: h.title, hint: `glossary · ${h.book_title}`, detailHtml, run };
    default:
      return { label: where, hint: kindLabel(h.kind), detailHtml, run };
  }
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

/** Pick a book and open it (`SPC f b`). */
export function findBook() {
  if (!needLibrary()) return;
  store.pick(
    'Open book',
    store.library!.books.map((b) => ({
      label: b.title,
      hint: kindLabel(b.kind),
      search: b.id,
      run: () => store.openBook(b.id),
    })),
  );
}

/** The glossary of every book (`SPC s g`): names, aliases, notes. */
export async function glossary() {
  if (!needLibrary()) return;
  try {
    const all = await api.entities();
    if (!all.length) return store.notify('No glossary yet: run `tametable library enrich` to build one');
    store.pick(
      'Glossary',
      all.map((e) => ({
        label: e.name,
        hint: `${e.type} · ${e.book_title}`,
        search: [...e.aliases, e.note].join(' '),
        detailHtml: markRanges(e.note, []),
        run: () => store.openBook(e.book, e.locs[0] ?? null),
      })),
    );
  } catch (e) {
    store.notify(e instanceof ApiError ? e.message : String(e));
  }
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
