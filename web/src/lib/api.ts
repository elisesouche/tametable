import type {
  BookCite,
  BookDoc,
  BookSection,
  Config,
  FullRecord,
  Hit,
  Issue,
  LibraryInfo,
  LibraryStatus,
  LinkEdge,
  Mention,
  RecordHit,
  PlaceFeature,
  SceneGraph,
  Summary,
} from './types';

export class ApiError extends Error {
  constructor(
    public status: number,
    public body: any,
  ) {
    super(body?.error ?? `HTTP ${status}`);
  }
}

async function call<T>(method: string, url: string, body?: unknown, raw?: Blob): Promise<T> {
  const res = await fetch(url, {
    method,
    headers: body !== undefined ? { 'content-type': 'application/json' } : undefined,
    body: raw ?? (body !== undefined ? JSON.stringify(body) : undefined),
  });
  const data = await res.json().catch(() => null);
  if (!res.ok) throw new ApiError(res.status, data);
  return data as T;
}

const q = (id: string) => `id=${encodeURIComponent(id)}`;

export const api = {
  config: () => call<Config>('GET', '/api/config'),
  records: () => call<Summary[]>('GET', '/api/records'),
  record: (id: string) => call<{ record: FullRecord; text: string }>('GET', `/api/record?${q(id)}`),
  save: (id: string, text: string, base_hash: string | null) =>
    call<{ hash: string; record: FullRecord }>('PUT', `/api/record?${q(id)}`, { text, base_hash }),
  create: (args: { kind?: string; parent?: string; title: string; body?: string }) =>
    call<{ id: string }>('POST', '/api/record', args),
  remove: (id: string) => call<{ ok: true }>('DELETE', `/api/record?${q(id)}`),
  rename: (id: string, new_id: string) =>
    call<{ id: string; rewrites: number }>('POST', '/api/record/rename', { id, new_id }),
  move: (id: string, kind: string) => call<{ ok: true }>('POST', '/api/record/move', { id, kind }),
  setField: (id: string, key: string, value: unknown) =>
    call<{ hash: string }>('POST', '/api/record/field', { id, key, value }),
  attach: (id: string, file: File) =>
    call<{ path: string }>(
      'POST',
      `/api/record/attach?${q(id)}&name=${encodeURIComponent(file.name || 'pasted.png')}`,
      undefined,
      file,
    ),
  backlinks: (id: string) => call<Summary[]>('GET', `/api/backlinks?${q(id)}`),
  searchRecords: (query: string, limit = 40) =>
    call<RecordHit[]>('GET', `/api/search?${new URLSearchParams({ q: query, limit: String(limit) })}`),
  mentions: (id: string) => call<Mention[]>('GET', `/api/mentions?${q(id)}`),
  linkMention: (m: { from: string; target: string; start: number; end: number }) =>
    call<{ hash: string }>('POST', '/api/record/link-mention', m),
  scenes: () => call<SceneGraph>('GET', '/api/graph/scenes'),
  links: () => call<{ edges: LinkEdge[] }>('GET', '/api/graph/links'),
  places: () => call<{ features: PlaceFeature[] }>('GET', '/api/places'),
  issues: () => call<Issue[]>('GET', '/api/issues'),
  vaults: () =>
    call<{ current: string; recent: { path: string; name: string; valid: boolean }[] }>('GET', '/api/vaults'),
  openVault: (path: string, create = false) =>
    call<{ path: string }>('POST', '/api/vault/open', { path, create }),
  chat: (args: { id?: string; question?: string; continue?: boolean }) =>
    call<{ ok: true; terminal: string }>('POST', '/api/chat', args),
  library: () => call<{ library: LibraryInfo | null; error?: string }>('GET', '/api/library'),
  libraryJob: () => call<LibraryStatus>('GET', '/api/library/job'),
  cancelLibraryJob: () => call<{ ok: true }>('POST', '/api/library/job/cancel', {}),
  reindex: (force = false) => call<{ ok: true }>('POST', '/api/library/index', { force }),
  bookDocs: (book?: string) =>
    call<BookSection[]>('GET', `/api/library/docs${book ? `?book=${encodeURIComponent(book)}` : ''}`),
  bookDoc: (q: { book: string; section?: string; loc?: string | null }) => {
    const p = new URLSearchParams({ book: q.book });
    if (q.section) p.set('section', q.section);
    else if (q.loc) p.set('loc', q.loc);
    return call<BookDoc>('GET', `/api/library/doc?${p}`);
  },
  bookCitations: (book: string, section: string) =>
    call<BookCite[]>(
      'GET',
      `/api/library/citations?book=${encodeURIComponent(book)}&section=${encodeURIComponent(section)}`,
    ),
  /** Show the book's PDF in the system's viewer, at a page. */
  openBookExternal: (book: string, loc?: string | null) =>
    call<{ ok: true; viewer: string; page: number }>('POST', '/api/library/open', { book, loc }),
  searchBooks: (query: string, f: { book?: string; kind?: string; limit?: number } = {}) => {
    const p = new URLSearchParams({ q: query });
    for (const [k, v] of Object.entries(f)) if (v != null && v !== '') p.set(k, String(v));
    return call<Hit[]>('GET', `/api/library/search?${p}`);
  },
  geocode: (q: string) =>
    call<{ results: { label: string; lat: number; lon: number; kind: string }[] }>(
      'GET',
      `/api/geocode?q=${encodeURIComponent(q)}`,
    ),
};

/** URL of a vault file. */
export function fileUrl(vaultPath: string): string {
  return '/files/' + vaultPath.split('/').map(encodeURIComponent).join('/');
}
