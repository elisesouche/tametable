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

/** Same resolution order as the server: id, id (any case), title/alias. */
export function resolve(target: string, records: Map<string, Summary>): Summary | undefined {
  const exact = records.get(target);
  if (exact) return exact;
  const lower = target.toLowerCase();
  for (const r of records.values()) if (r.id.toLowerCase() === lower) return r;
  for (const r of records.values()) {
    if (r.title.toLowerCase() === lower || r.aliases.some((a) => a.toLowerCase() === lower)) return r;
  }
  return undefined;
}

/** Display text of a link: alias, else the target's title, else the raw target. */
export function linkLabel(l: Pick<ParsedLink, 'target' | 'alias' | 'heading'>, records: Map<string, Summary>): string {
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
