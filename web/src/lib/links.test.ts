import { describe, expect, it } from 'vitest';
import {
  bookTarget,
  citation,
  excerpt,
  headingLine,
  joinPath,
  linkLabel,
  locLabel,
  markRanges,
  nextTarget,
  parseLinks,
  plainText,
  refId,
  relpath,
  resolve,
} from './links';
import type { Summary } from './types';

const rec = (id: string, title: string, aliases: string[] = []): Summary => ({
  id, title, aliases, kind: 'character', tags: [], parent: null, path: `characters/${id}.md`, hash: '',
});
const records = new Map([
  ['theano', rec('theano', 'Théano Papadopoulou', ['Théano'])],
  ['police', rec('police', 'Police')],
]);

describe('parseLinks', () => {
  it('finds links with alias, heading and embed', () => {
    const t = 'a [[theano|T]] b ![[police#Rez]] [[ x ]]';
    const ls = parseLinks(t, 10);
    expect(ls.map((l) => l.target)).toEqual(['theano', 'police', 'x']);
    expect(ls[0]).toMatchObject({ alias: 'T', from: 12, to: 24, targetFrom: 14 });
    expect(ls[1]).toMatchObject({ embed: true, heading: 'Rez' });
    expect(t.slice(ls[2].targetFrom - 10, ls[2].targetFrom - 10 + 1)).toBe('x');
  });
});

describe('resolve and label', () => {
  it('resolves ids, case, titles and aliases', () => {
    expect(resolve('theano', records)?.id).toBe('theano');
    expect(resolve('POLICE', records)?.id).toBe('police');
    expect(resolve('théano', records)?.id).toBe('theano');
    expect(resolve('nobody', records)).toBeUndefined();
  });
  it('prefers an id in any case over a title, and the first record on ties', () => {
    const m = new Map([
      ['a', rec('a', 'Bob')],
      ['b', rec('b', 'Same')],
      ['bob', rec('bob', 'Same')],
    ]);
    expect(resolve('BOB', m)?.id).toBe('bob');
    expect(resolve('same', m)?.id).toBe('b');
  });
  it('labels links', () => {
    expect(linkLabel({ target: 'theano', alias: null, heading: null }, records)).toBe('Théano Papadopoulou');
    expect(linkLabel({ target: 'theano', alias: 'elle', heading: null }, records)).toBe('elle');
    expect(linkLabel({ target: 'police', alias: null, heading: 'PV' }, records)).toBe('Police › PV');
    expect(linkLabel({ target: 'zzz', alias: null, heading: null }, records)).toBe('zzz');
  });
});

describe('ref values', () => {
  it('reads ids, wikilinks and {to, label}', () => {
    expect(refId('theano')).toBe('theano');
    expect(refId(' [[police/audition|the audition]] ')).toBe('police/audition');
    expect(refId('[[intro#Début]]')).toBe('intro');
    expect(refId('[[ ]]')).toBeNull();
    expect(nextTarget({ to: '[[police]]', label: 'son adresse' })).toBe('police');
    expect(nextTarget('encheres')).toBe('encheres');
    expect(nextTarget({ label: 'x' })).toBeNull();
    expect(nextTarget(3)).toBeNull();
  });
});

describe('paths', () => {
  it('relpath / joinPath round trip', () => {
    expect(relpath('scenes', 'scenes/police/plan.png')).toBe('police/plan.png');
    expect(relpath('scenes/police', 'handouts/x/a b.png')).toBe('../../handouts/x/a b.png');
    expect(joinPath('scenes/police', '../../handouts/x/a b.png')).toBe('handouts/x/a b.png');
    expect(joinPath('scenes', './police/plan.png')).toBe('scenes/police/plan.png');
  });
});

describe('excerpt', () => {
  const text = '---\ntitle: X\n---\n\nIntro.\n\n\n\nMore.\n\n## Lieu\nUn café.\n- a\n';
  it('drops frontmatter and collapses blank runs', () => {
    expect(excerpt(text)).toEqual(['Intro.', '', 'More.', '', '## Lieu', 'Un café.', '- a']);
  });
  it('starts at a heading, any case', () => {
    expect(excerpt(text, 'lieu')).toEqual(['## Lieu', 'Un café.', '- a']);
    expect(excerpt(text, 'nope')[0]).toBe('Intro.');
  });
  it('truncates', () => {
    expect(excerpt(text, null, 2)).toEqual(['Intro.', '', '…']);
    expect(excerpt('', null)).toEqual([]);
  });
});

describe('plainText', () => {
  it('shows links by label and drops markup', () => {
    const recs = new Map([['fanilou', { id: 'fanilou', title: 'Damien Fanilou', aliases: [] } as unknown as Summary]]);
    expect(plainText('Voir [[fanilou]], [[fanilou|lui]], ![[x.png]] **gras** [site](http://a)', recs)).toBe(
      'Voir Damien Fanilou, lui,  gras site',
    );
  });
});

describe('book citations', () => {
  const books = new Map([['quintessence', { title: 'Quintessence', page_offset: 2 }]]);
  it('recognizes book targets', () => {
    expect(bookTarget('book:quintessence')).toBe('quintessence');
    expect(bookTarget('quintessence')).toBeNull();
    const [l] = parseLinks('voir [[book:quintessence#42]]');
    expect(l.target).toBe('book:quintessence');
    expect(l.heading).toBe('42');
  });
  it('labels them with the printed page', () => {
    const [l] = parseLinks('[[book:quintessence#42]]');
    expect(linkLabel(l, records, books)).toBe('Quintessence p. 40');
    expect(linkLabel({ ...l, heading: 'effet-rk' }, records, books)).toBe('Quintessence § effet-rk');
    expect(linkLabel({ target: 'book:nope', heading: '3', alias: null }, records, books)).toBe('nope p. 3');
    expect(linkLabel({ ...l, alias: 'la règle' }, records, books)).toBe('la règle');
    expect(plainText('cf. [[book:quintessence#42]]', records, books)).toBe('cf. Quintessence p. 40');
    // a book citation never resolves to a record
    expect(resolve('book:quintessence', records)).toBeUndefined();
  });
  it('builds citations and marks snippets', () => {
    expect(citation('codex-feu', '12')).toBe('[[book:codex-feu#12]]');
    expect(markRanges('a <b> élément c', [[6, 13]])).toBe('a &lt;b&gt; <mark>élément</mark> c');
    expect(locLabel('7')).toBe('p. 7');
  });
});

describe('headingLine', () => {
  const text = [
    '---',
    'title: T',
    '---',
    '# Début',
    '```',
    '## La Traque',
    '```',
    '## La Traque !',
    'texte',
    '### Fin ###',
  ].join('\n');
  it('finds a heading by its text, case and accents ignored, outside code', () => {
    expect(headingLine(text, 'debut')).toBe(3);
    expect(headingLine(text, 'la traque !')).toBe(7);
    expect(headingLine(text, 'Fin')).toBe(9);
  });
  it('finds a heading by its anchor', () => {
    expect(headingLine(text, 'la-traque')).toBe(7);
  });
  it('gives null when there is no such heading', () => {
    expect(headingLine(text, 'texte')).toBeNull();
    expect(headingLine(text, '  ')).toBeNull();
  });
});
