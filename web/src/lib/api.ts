import type {
  Config,
  EnrichReport,
  EntityHit,
  FullRecord,
  Hit,
  Issue,
  LibraryInfo,
  LibraryJob,
  LinkEdge,
  Mention,
  RecordHit,
  PlaceFeature,
  SceneGraph,
  Section,
  Summary,
  TocEntry,
  Unit,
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
  libraryJob: () => call<{ job: LibraryJob | null }>('GET', '/api/library/job'),
  cancelLibraryJob: () => call<{ ok: true }>('POST', '/api/library/job/cancel', {}),
  reindex: (force = false) => call<{ ok: true }>('POST', '/api/library/index', { force }),
  enrich: (args: { book?: string; stage?: string; dry_run?: boolean; force?: boolean; budget_usd?: number }) =>
    call<{ ok: true } & { report?: EnrichReport; log?: string[] }>('POST', '/api/library/enrich', args),
  toc: (book: string) =>
    call<{ toc: TocEntry[]; sections: Section[] }>('GET', `/api/library/toc?book=${encodeURIComponent(book)}`),
  searchBooks: (query: string, f: { book?: string; kind?: string; doctype?: string; limit?: number } = {}) => {
    const p = new URLSearchParams({ q: query });
    for (const [k, v] of Object.entries(f)) if (v != null && v !== '') p.set(k, String(v));
    return call<Hit[]>('GET', `/api/library/search?${p}`);
  },
  units: (book: string, loc?: string, count = 1) => {
    const p = new URLSearchParams({ book, count: String(count) });
    if (loc) p.set('loc', loc);
    return call<Unit[]>('GET', `/api/library/units?${p}`);
  },
  entities: (name?: string) =>
    call<EntityHit[]>('GET', `/api/library/entity${name ? `?name=${encodeURIComponent(name)}` : ''}`),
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

/** URL of a library book's PDF. */
export function bookUrl(id: string): string {
  return '/books/' + encodeURIComponent(id);
}
