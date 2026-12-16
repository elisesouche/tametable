import { describe, expect, it } from 'vitest';
import { findTables, splitRow } from './table';

describe('splitRow', () => {
  it('splits with or without outer pipes', () => {
    expect(splitRow('| a | b |')).toEqual(['a', 'b']);
    expect(splitRow('a | b')).toEqual(['a', 'b']);
  });
  it('keeps escaped pipes and pipes in code', () => {
    expect(splitRow('| a \\| b | `x|y` |')).toEqual(['a | b', '`x|y`']);
  });
  it('keeps empty cells', () => {
    expect(splitRow('| a |  | c |')).toEqual(['a', '', 'c']);
  });
});

describe('findTables', () => {
  const doc = [
    '---',
    'title: | x',
    '---',
    'texte',
    '',
    '| Nom | Ka |',
    '|:----|---:|',
    '| Théano | 3 |',
    '| [[a|b]] |',
    '',
    '```',
    '| a | b |',
    '|---|---|',
    '```',
    'x | y',
    '--|:-:',
    '1 | 2 | 3',
  ];
  const t = findTables(doc, 3);

  it('finds tables outside frontmatter and code', () => {
    expect(t.map((x) => [x.start, x.end])).toEqual([
      [5, 8],
      [14, 16],
    ]);
  });
  it('reads alignment and pads or trims rows', () => {
    expect(t[0].align).toEqual(['left', 'right']);
    expect(t[0].rows).toEqual([
      ['Théano', '3'],
      ['[[a', 'b]]'],
    ]);
    expect(t[1].align).toEqual([null, 'center']);
    expect(t[1].rows).toEqual([['1', '2']]);
  });
  it('needs a matching delimiter row', () => {
    expect(findTables(['| a | b |', '|---|'])).toEqual([]);
    expect(findTables(['a | b', 'texte'])).toEqual([]);
  });
});
