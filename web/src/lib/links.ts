// Pure helpers about wikilinks and paths, shared by the editor and panels.
import type { Summary } from './types';

export interface ParsedLink {
  from: number;
  to: number;
  target: string;
  targetFrom: number;
  heading: string | null;
  alias: string | null;
  embed: boolean;
}

const LINK = /(!?)\[\[([^[\]|#\n]+)(?:#([^[\]|\n]*))?(?:\|([^[\]\n]*))?\]\]/g;

/** Wikilinks in one line of text (offsets relative to `base`). */
export function parseLinks(text: string, base = 0): ParsedLink[] {
  const out: ParsedLink[] = [];
  for (const m of text.matchAll(LINK)) {
    const raw = m[2];
    const target = raw.trim();
    if (!target) continue;
    const lead = raw.length - raw.trimStart().length;
    const from = base + m.index!;
    out.push({
      from,
      to: from + m[0].length,
      target,
      targetFrom: from + m[1].length + 2 + lead,
      heading: m[3]?.trim() || null,
      alias: m[4]?.trim() || null,
      embed: m[1] === '!',
    });
  }
  return out;
}

interface ResolveIndex {
  /** Lowercased id → record. The first record in map order wins. */
  ids: Map<string, Summary>;
  /** Lowercased title or alias → record. The first record in map order wins. */
  names: Map<string, Summary>;
}

// The store derives a fresh map whenever the records change, so an index per
// map instance stays exact, and goes away with the map.
const indexes = new WeakMap<Map<string, Summary>, ResolveIndex>();

function indexOf(records: Map<string, Summary>): ResolveIndex {
  let ix = indexes.get(records);
  if (ix) return ix;
  ix = { ids: new Map(), names: new Map() };
  const add = (m: Map<string, Summary>, key: string, r: Summary) => {
    if (!m.has(key)) m.set(key, r);
  };
  for (const r of records.values()) {
    add(ix.ids, r.id.toLowerCase(), r);
    add(ix.names, r.title.toLowerCase(), r);
    for (const a of r.aliases) add(ix.names, a.toLowerCase(), r);
  }
  indexes.set(records, ix);
  return ix;
}

/**
 * Same resolution order as the server (`Vault::resolve`): id, id (any case),
 * title/alias. `records` must not be mutated after a first call: the index
 * built for it would go stale.
 */
export function resolve(target: string, records: Map<string, Summary>): Summary | undefined {
  const exact = records.get(target);
  if (exact) return exact;
  const lower = target.toLowerCase();
  const ix = indexOf(records);
  return ix.ids.get(lower) ?? ix.names.get(lower);
}

/**
 * The target of a ref value: `id`, `[[id]]`, `[[id|text]]` or `[[id#heading]]`.
 * Same as the server's `markdown::ref_id`.
 */
export function refId(value: string): string | null {
  let s = value.trim();
  if (s.startsWith('[[') && s.endsWith(']]')) s = s.slice(2, -2);
  s = s.split(/[|#]/)[0].trim();
  return s || null;
}

/** The target of a `next` entry: a ref value, or `{to, if}`. */
export function nextTarget(entry: unknown): string | null {
  const v = entry && typeof entry === 'object' ? (entry as { to?: unknown }).to : entry;
  return typeof v === 'string' ? refId(v) : null;
}

/** Display text of a link: alias, else the target's title, else the raw target. */
export function linkLabel(
  l: Pick<ParsedLink, 'target' | 'alias' | 'heading'>,
  records: Map<string, Summary>,
  books: Map<string, { title: string; page_offset: number }> = new Map(),
): string {
  if (bookTarget(l.target) !== null) return bookLinkLabel(l, books);
  if (l.alias) return l.alias;
  const r = resolve(l.target, records);
  const base = r ? r.title : l.target;
  return l.heading ? `${base} › ${l.heading}` : base;
}

export function dirname(path: string): string {
  const i = path.lastIndexOf('/');
  return i < 0 ? '' : path.slice(0, i);
}

/** `to` relative to directory `fromDir` (both `/`-separated vault paths). */
export function relpath(fromDir: string, to: string): string {
  const a = fromDir.split('/').filter(Boolean);
  const b = to.split('/').filter(Boolean);
  let i = 0;
  while (i < a.length && i < b.length && a[i] === b[i]) i++;
  return [...a.slice(i).map(() => '..'), ...b.slice(i)].join('/');
}

/** Resolve `rel` (relative to directory `dir`) into a vault path. */
export function joinPath(dir: string, rel: string): string {
  const parts = dir.split('/').filter(Boolean);
  for (const p of rel.split('/')) {
    if (p === '..') parts.pop();
    else if (p && p !== '.') parts.push(p);
  }
  return parts.join('/');
}

/** Markdown image destination, with or without `<…>`. */
export const IMAGE = /!\[[^\]\n]*\]\((?:<([^>\n]+)>|([^)\s]+))\)/g;

export function isImage(path: string): boolean {
  return /\.(png|jpe?g|gif|webp|svg|bmp)$/i.test(path);
}

export function streetViewUrl(lat: number, lon: number): string {
  return `https://www.google.com/maps/@?api=1&map_action=pano&viewpoint=${lat},${lon}`;
}

/** Lowercase, without accents: how heading names are compared. */
const foldText = (s: string) => s.normalize('NFD').replace(/\p{M}/gu, '').toLowerCase().trim();
/** `La Traque !` → `la-traque`: GitHub-style anchors also name a heading. */
const anchor = (s: string) => foldText(s).replace(/[^\p{L}\p{N}]+/gu, '-').replace(/^-|-$/g, '');

/**
 * The 0-based line of the ATX heading named `heading` in `text` (outside
 * fenced code), by its text or its anchor, case and accents ignored; null if
 * there is none. `[[id#heading]]` links land there.
 */
export function headingLine(text: string, heading: string): number | null {
  const want = foldText(heading);
  const wantAnchor = anchor(heading);
  if (!want) return null;
  let fence: string | null = null;
  const lines = text.split('\n');
  for (let i = 0; i < lines.length; i++) {
    const l = lines[i];
    const f = /^\s{0,3}(`{3,}|~{3,})/.exec(l)?.[1];
    if (f && (fence === null || (f[0] === fence[0] && f.length >= fence.length))) {
      fence = fence === null ? f : null;
      continue;
    }
    if (fence !== null) continue;
    const h = /^#{1,6}[ \t]+(.*?)[ \t]*#*[ \t]*$/.exec(l)?.[1];
    if (h !== undefined && (foldText(h) === want || anchor(h) === wantAnchor)) return i;
  }
  return null;
}

/**
 * The start of a record's body, for a link preview: no frontmatter, from
 * `heading` on if it is given and found, blank runs collapsed, at most
 * `maxLines` lines or about `maxChars` characters (then a last `…` line).
 */
export function excerpt(text: string, heading: string | null = null, maxLines = 14, maxChars = 900): string[] {
  const body = text.replace(/^---[ \t]*\r?\n[\s\S]*?\r?\n(?:---|\.\.\.)[ \t]*(?:\r?\n|$)/, '');
  let all = body.split(/\r?\n/);
  const at = heading ? headingLine(all.join('\n'), heading) : null;
  if (at !== null) all = all.slice(at);
  const lines = all.filter((l, i) => l.trim() || (i > 0 && all[i - 1].trim()));
  while (lines.length && !lines[0].trim()) lines.shift();
  while (lines.length && !lines[lines.length - 1].trim()) lines.pop();
  const out: string[] = [];
  let chars = 0;
  for (const l of lines) {
    if (out.length >= maxLines || chars >= maxChars) {
      out.push('…');
      break;
    }
    out.push(l);
    chars += l.length;
  }
  return out;
}

/** A line of Markdown as plain text: links shown by their label, images and bold markers dropped. */
export function plainText(
  line: string,
  records: Map<string, Summary>,
  books: Map<string, { title: string; page_offset: number }> = new Map(),
): string {
  let out = '';
  let at = 0;
  for (const l of parseLinks(line)) {
    out += line.slice(at, l.from) + (l.embed ? '' : linkLabel(l, records, books));
    at = l.to;
  }
  out += line.slice(at);
  return out
    .replace(/!\[[^\]\n]*\]\([^)\n]*\)/g, '')
    .replace(/\[([^\]\n]*)\]\([^)\n]*\)/g, '$1')
    .replace(/(\*\*|__)(.+?)\1/g, '$2');
}

// ------------------------------------------------------------ book citations

/** Link targets with this prefix cite a library book: `[[book:<id>#<loc>]]`. Same as `markdown::BOOK_PREFIX`. */
export const BOOK_PREFIX = 'book:';

/** The book id of a `book:` link target, else null. */
export function bookTarget(target: string): string | null {
  return target.startsWith(BOOK_PREFIX) ? target.slice(BOOK_PREFIX.length).trim() : null;
}

/** `p. 42` for a page (the printed number, `page_offset` applied), `§ anchor` otherwise. */
export function locLabel(loc: string, pageOffset = 0): string {
  return /^\d+$/.test(loc) ? `p. ${Number(loc) - pageOffset}` : `§ ${loc}`;
}

/** Display text of a book citation: alias, else `Title p. 42`; unknown books keep their id. */
export function bookLinkLabel(
  l: Pick<ParsedLink, 'target' | 'alias' | 'heading'>,
  books: Map<string, { title: string; page_offset: number }>,
): string {
  if (l.alias) return l.alias;
  const id = bookTarget(l.target) ?? l.target;
  const b = books.get(id);
  const title = b?.title ?? id;
  return l.heading ? `${title} ${locLabel(l.heading, b?.page_offset ?? 0)}` : title;
}

/** A citation to paste in a record. */
export function citation(book: string, loc: string): string {
  return `[[${BOOK_PREFIX}${book}#${loc}]]`;
}

/** HTML of `text` with the UTF-16 `ranges` wrapped in `<mark>`, everything escaped. */
export function markRanges(text: string, ranges: [number, number][]): string {
  const esc = (s: string) => s.replace(/[&<>"]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' })[c]!);
  let out = '';
  let at = 0;
  for (const [a, b] of [...ranges].sort((x, y) => x[0] - y[0])) {
    if (a < at) continue;
    out += esc(text.slice(at, a)) + '<mark>' + esc(text.slice(a, b)) + '</mark>';
    at = b;
  }
  return out + esc(text.slice(at));
}
