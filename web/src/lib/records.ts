// Record commands shared by the leader keys and the panels: finding,
// creating, renaming, moving, deleting records, the issues, the journal.
import { api, ApiError } from './api';
import { markRanges } from './links';
import * as outline from './cm/outline';
import { store, type PaletteItem } from './store.svelte';
import type { Summary } from './types';

/** Run an API action, telling the user (rather than throwing) if it fails. */
export async function guard(f: () => Promise<void>) {
  try {
    await f();
  } catch (e) {
    store.notify(e instanceof ApiError ? e.message : String(e));
  }
}

/** Kind, and parent for a sub-note: the hint of a record in a finder. */
function recordHint(r: Summary) {
  const kind = store.kindLabel(r.kind);
  return r.parent ? `${kind} › ${store.byId.get(r.parent)?.title ?? r.parent}` : kind;
}

export function recordItem(r: Summary): PaletteItem {
  return {
    label: r.title,
    hint: recordHint(r),
    // matched too: the id, the aliases and the tags (as #tag)
    search: [r.id, ...r.aliases, ...r.tags.map((t) => `#${t}`)].join(' '),
    run: () => store.open(r.id),
  };
}

export function findRecord(kind?: string) {
  const items = store.records.filter((r) => !kind || r.kind === kind).map(recordItem);
  store.pick(kind ? `Find ${store.kindLabel(kind).toLowerCase()}` : 'Find record', items);
}

/** Pick a tag, then a record carrying it (`SPC f t`). */
export function findByTag() {
  const byTag = new Map<string, Summary[]>();
  for (const r of store.records) for (const t of r.tags) byTag.set(t, [...(byTag.get(t) ?? []), r]);
  if (!byTag.size) return store.notify('No record has tags (`tags: [...]` in the frontmatter)');
  store.pick(
    'Find by tag',
    [...byTag]
      .sort(([a], [b]) => a.localeCompare(b, 'fr'))
      .map(([t, rs]) => ({
        label: `#${t}`,
        hint: `${rs.length} record${rs.length > 1 ? 's' : ''}`,
        run: () => store.pick(`#${t}`, rs.map(recordItem)),
      })),
  );
}

/** Records opened lately, most recent first; the first one is the previous record, like Doom's `SPC ,`. */
export function recentRecords() {
  const items = store.recent
    .filter((id) => id !== store.current)
    .map((id): PaletteItem | null => {
      const r = store.byId.get(id);
      if (r) return recordItem(r);
      // a section of a book opened lately
      const d = store.bookSections.has(id) ? store.describe(id) : null;
      return d ? { label: d.title, hint: d.hint, search: id, run: () => store.open(id) } : null;
    })
    .filter((i): i is PaletteItem => !!i);
  store.pick('Recent records', items);
}

/** Full-text search over the records (`SPC s s`): titles, aliases, tags and bodies; a hit opens at its line. */
export function searchRecords(initial = '') {
  store.search(
    'Search records',
    async (q) =>
      (await api.searchRecords(q))
        .map((h): PaletteItem | null => {
          const r = store.byId.get(h.id);
          if (!r) return null;
          return {
            label: r.title,
            hint: recordHint(r),
            detailHtml: h.snippet ? markRanges(h.snippet, h.highlights) : undefined,
            run: () => store.openAt(r.id, h.line != null ? { line: h.line } : null),
          };
        })
        .filter((i): i is PaletteItem => !!i),
    initial,
  );
}

/** The id of the open record; says so (and gives null) when a book section is open instead. */
export function recordId(): string | null {
  if (store.current && store.byId.has(store.current)) return store.current;
  store.notify('This is a book section, not a record');
  return null;
}

/** Create a record (of a kind, or as a sub-note of `parent`), then open it in the editor. */
export function createAndOpen(args: { kind?: string; parent?: string; title: string }) {
  return guard(async () => {
    const { id } = await api.create(args);
    await store.refresh();
    store.open(id);
    store.focus('editor');
  });
}

/** Pick a kind in the finder, then run `then` with it. */
export function pickKind(prompt: string, then: (kind: string) => void | Promise<void>) {
  store.pick(
    prompt,
    (store.config?.kind ?? []).map((k) => ({ label: k.label, hint: k.name, run: () => then(k.name) })),
  );
}

export function newRecord(kind?: string) {
  const create = async (k: string) => {
    const title = await store.ask(`New ${store.kindLabel(k).toLowerCase()}: title`);
    if (title) await createAndOpen({ kind: k, title });
  };
  if (kind) return create(kind);
  pickKind('New record: kind', create);
}

/** Offer to create the record a broken link points to, titled after the link. */
export function createLinkTarget(target: string) {
  pickKind(`"${target}" does not exist. Create it as…`, (kind) => createAndOpen({ kind, title: target }));
}

export async function newChild() {
  const parent = recordId();
  if (!parent) return;
  const title = await store.ask(`New sub-note of ${store.byId.get(parent)?.title}: title`);
  if (title) await createAndOpen({ parent, title });
}

export async function renameRecord(id = recordId()) {
  if (!id || id === 'campaign') return;
  const last = id.split('/').pop()!;
  const next = await store.ask(`Rename id of ${store.byId.get(id)?.title} (links are rewritten)`, last);
  if (!next || next === last) return;
  await guard(async () => {
    const r = await api.rename(id, next);
    store.followRenames({ [id]: r.id });
    await store.refresh();
    store.notify(`Renamed to ${r.id}: ${r.rewrites} link(s) rewritten`);
  });
}

export function moveRecord(id = recordId()) {
  if (!id || id === 'campaign' || store.byId.get(id)?.parent) return;
  pickKind(`Move ${store.byId.get(id)?.title} to kind`, (kind) =>
    guard(async () => {
      await api.move(id, kind);
      await store.refresh();
      store.notify(`Moved to ${store.kindLabel(kind)}`);
    }),
  );
}

export function deleteRecord(id = recordId()) {
  if (!id) return;
  const title = store.byId.get(id)?.title ?? id;
  store.pick(`Delete ${title}? (moved to .tametable/trash)`, [
    { label: 'No, keep it', run: () => {} },
    {
      label: `Yes, delete ${title}`,
      run: () =>
        guard(async () => {
          await api.remove(id);
          if (store.current === id) store.leave();
          await store.refresh();
          store.notify(`Deleted ${title}`);
        }),
    },
  ]);
}

export function showIssues() {
  const items: PaletteItem[] = store.issues.map((i) => {
    switch (i.type) {
      case 'broken-link':
        return { label: `Broken link [[${i.target}]]`, hint: i.from, run: () => store.open(i.from) };
      case 'frontmatter-error':
        return { label: `Frontmatter: ${i.error}`, hint: i.id, run: () => store.open(i.id) };
      case 'isolated-scene':
        return { label: 'Scene with no edges', hint: i.id, run: () => store.open(i.id) };
      case 'cycle':
        return { label: `Cycle: ${i.ids.join(' → ')}`, hint: 'scenes', run: () => store.open(i.ids[0]) };
      case 'config-error':
        return { label: `config.toml: ${i.error}`, hint: 'the last good config is in use', run: () => {} };
      case 'bad-book-ref':
        return { label: `Unknown book citation [[${i.target}]]`, hint: i.from, run: () => store.open(i.from) };
      case 'duplicate-id':
        return { label: `Duplicate id ${i.id}`, hint: i.paths.join(', '), run: () => {} };
      default:
        return { label: `${i.type}: ${i.path}`, run: () => {} };
    }
  });
  if (!items.length) return store.notify('No issues');
  store.pick(`Issues (${items.length})`, items);
}

const JOURNAL = 'journal';

/** Today's local date, `YYYY-MM-DD`. */
function today() {
  const d = new Date();
  const pad = (n: number) => String(n).padStart(2, '0');
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
}

/** `text` ending with the heading `h`, unless a line already is `h`. */
function withHeading(text: string, h: string): string | null {
  if (text.split('\n').some((l) => l.trim() === h)) return null;
  return `${text.replace(/\s*$/, '')}\n\n${h}\n\n`;
}

/**
 * The global journal (`SPC n j`): one note, `notes/journal.md`, created on
 * first use. Opening it adds a `## YYYY-MM-DD` heading for today if there is
 * none yet, and puts the cursor at the end, ready to write.
 */
export function openJournal() {
  return guard(async () => {
    if (!store.byId.has(JOURNAL)) {
      await api.create({ kind: 'note', title: 'Journal', body: '' });
      await store.refresh();
    }
    const heading = `## ${today()}`;
    if (store.current === JOURNAL && store.currentRecord?.id === JOURNAL) {
      // the editor shows it, maybe with unsaved text: add the heading there (the autosave writes it)
      outline.onEditor((v) => {
        const text = v.state.doc.toString();
        const next = withHeading(text, heading);
        if (next !== null) {
          const keep = text.replace(/\s*$/, '').length;
          v.dispatch({ changes: { from: keep, to: text.length, insert: next.slice(keep) } });
        }
        v.dispatch({ selection: { anchor: v.state.doc.length }, scrollIntoView: true });
      })();
      return;
    }
    const { record, text } = await api.record(JOURNAL);
    const next = withHeading(text, heading);
    if (next !== null) await api.save(JOURNAL, next, record.hash);
    store.openAt(JOURNAL, { end: true });
  });
}
