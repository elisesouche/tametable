// Orderless-style matching (like Emacs' orderless with Doom's vertico
// dispatchers): the query is split on spaces into components that must ALL
// match, in any order. A component matches as a literal substring or as a
// regexp. Case and accents are ignored on both sides (`theano` ~ `Théano`).
//
// Dispatchers (prefix or suffix): `!foo` must NOT match, `=foo` literal only,
// `~foo` flex (the letters in order, anything between them).

export type Range = [number, number];

interface Component {
  negate: boolean;
  /** Ranges matched in a folded string, or null. */
  match: (s: string) => Range[] | null;
}

/** Case- and accent-folded text, with a map from each folded index to the original one. */
export function fold(s: string): { text: string; map: number[] } {
  let text = '';
  const map: number[] = [];
  for (let i = 0; i < s.length; i++) {
    const f = s[i].normalize('NFD').replace(/\p{M}/gu, '').toLowerCase();
    for (let k = 0; k < f.length; k++) map.push(i);
    text += f;
  }
  map.push(s.length);
  return { text, map };
}

const escapeRe = (s: string) => s.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');

function literal(p: string): Component['match'] {
  return (s) => {
    const i = s.indexOf(p);
    return i < 0 ? null : [[i, i + p.length]];
  };
}

function regexp(p: string): Component['match'] | null {
  try {
    const re = new RegExp(p);
    return (s) => {
      const m = re.exec(s);
      return m ? [[m.index, m.index + m[0].length]] : null;
    };
  } catch {
    return null;
  }
}

function flex(p: string): Component['match'] {
  const re = new RegExp([...p].map(escapeRe).join('.*?'));
  return (s) => {
    const m = re.exec(s);
    if (!m) return null;
    // highlight each letter of the pattern
    const out: Range[] = [];
    let j = m.index;
    for (const c of p) {
      j = s.indexOf(c, j);
      out.push([j, j + 1]);
      j++;
    }
    return out;
  };
}

function component(raw: string): Component | null {
  let w = raw;
  let negate = false;
  let style: 'default' | 'literal' | 'flex' = 'default';
  for (;;) {
    const c = w[0] === '!' || w[0] === '=' || w[0] === '~' ? w[0] : w.length > 1 && /[=~]$/.test(w) ? w.at(-1)! : null;
    if (!c) break;
    w = w[0] === c ? w.slice(1) : w.slice(0, -1);
    if (c === '!') negate = true;
    else style = c === '=' ? 'literal' : 'flex';
  }
  const p = fold(w).text;
  if (!p) return null;
  if (style === 'literal') return { negate, match: literal(p) };
  if (style === 'flex') return { negate, match: flex(p) };
  const lit = literal(p);
  const re = regexp(p);
  return { negate, match: re ? (s) => lit(s) ?? re(s) : lit };
}

export interface Candidate {
  /** Shown and highlighted. */
  label: string;
  /** Also searched, never shown (ids, aliases…). */
  search?: string;
}

export interface Result<T> {
  item: T;
  /** Matched ranges in `label` (original indices), sorted, possibly overlapping. */
  ranges: Range[];
}

/**
 * Filter and rank `items`. Ranking: candidates whose label alone matches
 * every component first, then a label starting with the first component,
 * then shorter labels; otherwise the input order is kept.
 */
export function orderless<T extends Candidate>(query: string, items: T[], limit = 200): Result<T>[] {
  const comps = query.split(/\s+/).map(component).filter((c): c is Component => !!c);
  if (!comps.length) return items.slice(0, limit).map((item) => ({ item, ranges: [] }));
  const scored: { r: Result<T>; inLabel: boolean; prefix: boolean; i: number }[] = [];
  items.forEach((item, i) => {
    const label = fold(item.label);
    const rest = item.search ? fold(item.search).text : '';
    const ranges: Range[] = [];
    let inLabel = true;
    for (const c of comps) {
      const inL = c.match(label.text);
      const any = inL ?? (rest ? c.match(rest) : null);
      if (c.negate) {
        if (any) return;
        continue;
      }
      if (!any) return;
      if (inL) for (const [a, b] of inL) ranges.push([label.map[a], label.map[b]]);
      else inLabel = false;
    }
    ranges.sort((x, y) => x[0] - y[0]);
    const first = comps.find((c) => !c.negate)?.match(label.text);
    scored.push({ r: { item, ranges }, inLabel, prefix: !!first && first[0][0] === 0, i });
  });
  scored.sort(
    (a, b) =>
      Number(b.inLabel) - Number(a.inLabel) ||
      Number(b.prefix) - Number(a.prefix) ||
      a.r.item.label.length - b.r.item.label.length ||
      a.i - b.i,
  );
  return scored.slice(0, limit).map((s) => s.r);
}

/** `label` as HTML with the matched ranges wrapped in <mark>. */
export function highlight(label: string, ranges: Range[]): string {
  const esc = (s: string) => s.replace(/[&<>"']/g, (c) => `&#${c.charCodeAt(0)};`);
  let out = '';
  let at = 0;
  for (const [a0, b] of ranges) {
    const a = Math.max(a0, at);
    if (b <= a) continue;
    out += esc(label.slice(at, a)) + '<mark>' + esc(label.slice(a, b)) + '</mark>';
    at = b;
  }
  return out + esc(label.slice(at));
}
