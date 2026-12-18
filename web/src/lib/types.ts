export interface Summary {
  id: string;
  kind: string;
  title: string;
  aliases: string[];
  tags: string[];
  parent: string | null;
  path: string;
  hash: string;
}

export interface Link {
  target: string;
  heading: string | null;
  alias: string | null;
  embed: boolean;
}

export interface Ref {
  key: string;
  target: string;
  condition: string | null;
}

export interface Heading {
  level: number;
  text: string;
  line: number;
}

export interface FullRecord extends Summary {
  fields: Record<string, unknown>;
  frontmatter_error: string | null;
  links: Link[];
  refs: Ref[];
  headings: Heading[];
  children: string[];
  attachments: string[];
}

export interface KindDef {
  name: string;
  dir: string;
  label: string;
  refs: string[];
  fields: { key: string; label?: string }[];
}

export interface Config {
  game: string;
  library?: string;
  kind: KindDef[];
}

export interface SceneGraph {
  nodes: { id: string; title: string; act: unknown; status: string | null }[];
  edges: { from: string; to: string; condition: string | null }[];
}

export interface PlaceFeature {
  type: 'Feature';
  geometry: { type: 'Point'; coordinates: [number, number] };
  properties: {
    id: string;
    title: string;
    kind: string;
    address: string | null;
    related: { id: string; title: string; kind: string }[];
  };
}

export type Issue =
  | { type: 'config-error'; error: string }
  | { type: 'broken-link'; from: string; target: string }
  | { type: 'duplicate-id'; id: string; paths: string[] }
  | { type: 'outside-layout'; path: string }
  | { type: 'orphan-folder'; path: string }
  | { type: 'frontmatter-error'; id: string; error: string }
  | { type: 'cycle'; ids: string[] }
  | { type: 'isolated-scene'; id: string }
  | { type: 'bad-book-ref'; from: string; target: string };

export interface LinkEdge {
  from: string;
  to: string;
}

/** A record matching a full-text search (`/api/search`). */
export interface RecordHit {
  id: string;
  score: number;
  snippet: string;
  /** UTF-16 ranges in `snippet`. */
  highlights: [number, number][];
}

/** A plain-text mention of a record that is not a link yet (`/api/mentions`). */
export interface Mention {
  from: string;
  /** Byte range in `from`'s file: echo it back to link the mention. */
  start: number;
  end: number;
  line: number;
  before: string;
  text: string;
  after: string;
}

// ------------------------------------------------------------ library (books)

export interface BookStat {
  units: number;
  /** Units the quality gate flagged for repair. */
  flagged: number;
  /** Near-empty pages of a textual book (art, titles). */
  sparse: number;
  unrepaired: number;
  repaired: number;
  sections: number;
  entities: number;
  error?: string;
}

export interface Book {
  id: string;
  title: string;
  kind: string;
  format: 'pdf' | 'images' | 'text' | 'command';
  page_offset: number;
  /** Shown as a PDF; else as its extracted text. */
  pdf: boolean;
  stat: BookStat | null;
}

export interface LibraryInfo {
  name: string;
  manifest: string;
  indexed: boolean;
  building: boolean;
  books: Book[];
}

export interface TocEntry {
  title: string;
  level: number;
  /** Locator of the section's first unit. */
  start: string;
}

export interface Section extends TocEntry {
  end: string;
  entities: string[];
  summary: string;
  file: string;
}

export interface Unit {
  loc: string;
  text: string;
  method: 'extracted' | 'llm' | 'user';
  flag?: 'empty' | 'garbled' | 'fragmented' | 'sparse';
}

export interface Hit {
  doctype: 'unit' | 'section' | 'entity';
  book: string;
  book_title: string;
  kind: string;
  loc: string;
  /** `p. 42` (printed page) or `§ anchor`. */
  label: string;
  title: string;
  snippet: string;
  /** UTF-16 ranges in `snippet`. */
  highlights: [number, number][];
  score: number;
  citation: string;
}

export interface EntityHit {
  book: string;
  book_title: string;
  name: string;
  type: string;
  aliases: string[];
  note: string;
  locs: string[];
}

/** A long library task started from the Library tab. */
export interface LibraryJob {
  kind: 'index' | 'enrich';
  scope: string;
  running: boolean;
  log: string[];
  summary: string | null;
  failed: boolean;
}

export interface EnrichReport {
  calls: number;
  done: number;
  failed: number;
  kept: number;
  written: number;
  input_chars: number;
  cost_usd: number;
  stopped_by_budget: boolean;
  cancelled: boolean;
}
