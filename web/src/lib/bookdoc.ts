// Books as documents: a section of a book opens in the editor like a record,
// under the id `book:<book>/<slug>`. Pure helpers (unit-tested in bookdoc.test.ts).
import type { BookDoc, PageMark } from './types';

export const BOOK_DOC_PREFIX = 'book:';

export function bookDocId(book: string, slug: string): string {
  return `${BOOK_DOC_PREFIX}${book}/${slug}`;
}

/** The book and section of a document id, or null for a record id. */
export function parseBookDocId(id: string | null | undefined): { book: string; slug: string } | null {
  if (!id?.startsWith(BOOK_DOC_PREFIX)) return null;
  const rest = id.slice(BOOK_DOC_PREFIX.length);
  const i = rest.indexOf('/');
  if (i <= 0 || i === rest.length - 1) return null;
  return { book: rest.slice(0, i), slug: rest.slice(i + 1) };
}

export const isBookDocId = (id: string | null | undefined) => parseBookDocId(id) !== null;

/** The page a line is on: the last page starting at or before it (the later of two sharing a line). */
export function pageAt(pages: PageMark[], line: number): PageMark | null {
  let at: PageMark | null = null;
  for (const p of pages) {
    if (p.line > line) break;
    at = p;
  }
  return at;
}

/** The line where page `loc` starts, if the section has it. */
export function lineOfPage(pages: PageMark[], loc: string): number | null {
  return pages.find((p) => p.loc === loc)?.line ?? null;
}

/** The text of page `loc`: from its first line up to where the next page starts. */
export function pageText(doc: Pick<BookDoc, 'text' | 'pages'>, loc: string): string {
  const i = doc.pages.findIndex((p) => p.loc === loc);
  if (i < 0) return '';
  const start = doc.pages[i].line;
  // an empty page shares its line with the one after it
  if (doc.pages[i + 1]?.line === start) return '';
  const lines = doc.text.split('\n');
  const next = doc.pages.slice(i + 1).find((p) => p.line > start);
  return lines.slice(start, next ? next.line : lines.length).join('\n').trim();
}
