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
  /** 0-based line of the snippet in the file; null when only the title matched. */
  line: number | null;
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
  /** Units whose text is still bad after OCR (or that OCR never saw). */
  unreadable: number;
  /** Near-empty pages (art, titles). */
  sparse: number;
  /** Units whose text came from OCR. */
  ocr: number;
  error?: string;
}

export interface Book {
  id: string;
  title: string;
  kind: string;
  format: 'pdf' | 'images' | 'text' | 'command';
  page_offset: number;
  /** The source is a PDF an external viewer can open at a page. */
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

/** One document of a book: a stretch of pages, opened like a record as `book:<book>/<slug>`. */
export interface BookSection {
  book: string;
  slug: string;
  title: string;
  /** Titles of the enclosing chapters, outermost first. */
  path: string[];
  level: number;
  /** Index of its first and last unit. */
  first: number;
  last: number;
  first_loc: string;
  last_loc: string;
}

export interface PageMark {
  loc: string;
  /** 0-based line of the composed text where the page starts. */
  line: number;
}

export interface SectionRef {
  slug: string;
  title: string;
}

/** A section composed into one Markdown text. */
export interface BookDoc {
  book: string;
  section: BookSection;
  /** Position of the section in the book (0-based) and how many there are. */
  index: number;
  count: number;
  text: string;
  pages: PageMark[];
  prev: SectionRef | null;
  next: SectionRef | null;
}

/** A record citing a page of a section. */
export interface BookCite {
  id: string;
  title: string;
  kind: string;
  loc: string;
}

export interface Hit {
  book: string;
  book_title: string;
  kind: string;
  loc: string;
  /** `p. 42` (printed page) or `§ anchor`. */
  label: string;
  snippet: string;
  /** UTF-16 ranges in `snippet`. */
  highlights: [number, number][];
  score: number;
  citation: string;
}

/** The re-index, started from the Library tab. */
/** What a running build is doing (the start-up one or a task started here). */
export interface LibraryProgress {
  phase: 'extracting' | 'indexing' | 'saving';
  /** Books in the manifest, and how many are through the current phase. */
  books: number;
  done: number;
  /** The books being extracted right now. */
  active: { book: string; step: 'reading text' | 'OCR' | 'outline'; done: number; total: number }[];
}

export interface LibraryStatus {
  job: LibraryJob | null;
  building: boolean;
  progress: LibraryProgress | null;
  /** Seconds since the build started. */
  elapsed: number | null;
}

export interface LibraryJob {
  kind: 'index';
  scope: string;
  running: boolean;
  log: string[];
  summary: string | null;
  failed: boolean;
}
