// GFM pipe tables, line-based and pure (like outline.ts): find them in a
// document's lines and split their rows into cells.

export type Align = 'left' | 'center' | 'right' | null;

export interface Table {
  /** 0-based index of the header line. */
  start: number;
  /** 0-based index of the last row (inclusive). */
  end: number;
  header: string[];
  align: Align[];
  rows: string[][];
}

const DELIM_CELL = /^\s*:?-+:?\s*$/;
const FENCE = /^\s*(```|~~~)/;

/** The cells of a table row: outer pipes optional, `\|` and pipes inside code spans kept. */
export function splitRow(line: string): string[] {
  let s = line.trim();
  if (s.startsWith('|')) s = s.slice(1);
  if (s.endsWith('|') && !s.endsWith('\\|')) s = s.slice(0, -1);
  const cells: string[] = [];
  let cur = '';
  let code = 0; // length of the open code span's backtick run, 0 outside
  for (let i = 0; i < s.length; i++) {
    const c = s[i];
    if (c === '\\' && s[i + 1] === '|') {
      cur += '|';
      i++;
    } else if (c === '`') {
      let n = 1;
      while (s[i + n] === '`') n++;
      if (code === 0) code = n;
      else if (code === n) code = 0;
      cur += s.slice(i, i + n);
      i += n - 1;
    } else if (c === '|' && code === 0) {
      cells.push(cur.trim());
      cur = '';
    } else cur += c;
  }
  cells.push(cur.trim());
  return cells;
}

function delimiter(line: string): Align[] | null {
  if (!line.includes('-')) return null;
  const t = line.trim();
  if (!t.includes('|') && !/^:?-+:?$/.test(t)) return null;
  const cells = splitRow(line);
  if (!cells.every((c) => DELIM_CELL.test(c))) return null;
  return cells.map((c) => {
    const l = c.startsWith(':');
    const r = c.endsWith(':');
    return l && r ? 'center' : r ? 'right' : l ? 'left' : null;
  });
}

function isRow(line: string): boolean {
  return line.includes('|') && line.trim() !== '';
}

/** Tables in `lines`, skipping the frontmatter (lines up to `skip`, exclusive) and fenced code. */
export function findTables(lines: string[], skip = 0): Table[] {
  const out: Table[] = [];
  let fence: string | null = null;
  for (let i = skip; i < lines.length; i++) {
    const line = lines[i];
    const f = FENCE.exec(line);
    if (fence) {
      if (f && f[1] === fence) fence = null;
      continue;
    }
    if (f) {
      fence = f[1];
      continue;
    }
    if (i + 1 >= lines.length || !isRow(line)) continue;
    const align = delimiter(lines[i + 1]);
    if (!align) continue;
    const header = splitRow(line);
    if (header.length !== align.length) continue;
    const rows: string[][] = [];
    let j = i + 2;
    while (j < lines.length && isRow(lines[j]) && !FENCE.test(lines[j])) {
      const cells = splitRow(lines[j]);
      // GFM: extra cells are dropped, missing ones are empty
      rows.push(Array.from({ length: header.length }, (_, k) => cells[k] ?? ''));
      j++;
    }
    out.push({ start: i, end: j - 1, header, align, rows });
    i = j - 1;
  }
  return out;
}
