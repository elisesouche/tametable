import { describe, expect, it } from 'vitest';
import {
  cycleBullet, insertSibling, moveNode, Outline, shiftLevel, toggleCheckbox, toggleHeading, type Cursor,
} from './outline';

const doc = (s: string) => s.split('\n');
const at = (line: number, ch = 0): Cursor => ({ line, ch });

const NOTE = doc(`---
title: Note
# not a heading
- not an item
---
# Title

intro

## A

text of A

### A1

- one
  - one.a
  - one.b
- two
lazy line of two
- three

## B

\`\`\`
# not a heading either
- nor an item
\`\`\`

## C
`);

describe('Outline', () => {
  const o = new Outline(NOTE);

  it('skips frontmatter and fenced code', () => {
    expect(o.body).toBe(5);
    expect(o.headings().map((h) => h.text)).toEqual(['Title', 'A', 'A1', 'B', 'C']);
    expect(o.node(2)).toBeNull();
    expect(o.node(3)).toBeNull();
    expect(o.node(26)).toBeNull();
  });

  it('parses items', () => {
    const it = o.item(15)!;
    expect(it).toMatchObject({ indent: 0, marker: '-', content: 2, child: 2, check: null });
    expect(o.item(16)).toMatchObject({ indent: 2 });
    expect(new Outline(['12) [x] done']).item(0)).toMatchObject({ num: 12, delim: ')', check: 'x', content: 8, child: 4 });
    expect(new Outline(['---']).item(0)).toBeNull();
    expect(new Outline(['* * *']).item(0)).toBeNull();
  });

  it('measures subtrees without trailing blanks', () => {
    expect(o.end(o.heading(9)!)).toBe(20); // ## A ends with "- three"
    expect(o.end(o.heading(5)!)).toBe(29); // # Title holds everything
    expect(o.end(o.item(15)!)).toBe(17);
    expect(o.end(o.item(18)!)).toBe(19); // lazy continuation
  });

  it('navigates siblings, parents and children', () => {
    const a = o.heading(9)!;
    expect(o.next(a)?.line).toBe(22);
    expect(o.prev(o.heading(22)!)?.line).toBe(9);
    expect(o.prev(a)).toBeNull();
    expect(o.next(o.heading(13)!)).toBeNull(); // ### A1 has no level-3 sibling
    expect(o.parent(o.heading(13)!)?.line).toBe(9);
    expect(o.children(o.heading(5)!).map((n) => n.line)).toEqual([9, 22, 29]);
    const one = o.item(15)!;
    expect(o.next(one)?.line).toBe(18);
    expect(o.next(o.item(18)!)?.line).toBe(20);
    expect(o.prev(o.item(20)!)?.line).toBe(18);
    expect(o.prev(one)).toBeNull();
    expect(o.children(one).map((n) => n.line)).toEqual([16, 17]);
    expect(o.parent(o.item(16)!)?.line).toBe(15);
    expect(o.parent(one)?.line).toBe(13);
    expect(o.at(19)?.line).toBe(18);
    expect(o.at(11)?.line).toBe(9);
    expect(o.at(7)?.line).toBe(5);
  });

  it('gives fold ranges and heading bodies', () => {
    expect(o.foldRange(o.heading(9)!)).toEqual([9, 20]);
    expect(o.foldRange(o.heading(29)!)).toBeNull();
    expect(o.bodyEnd(o.heading(9)!)).toBe(11);
    expect(o.bodyEnd(o.heading(13)!)).toBe(20);
  });
});

describe('editing', () => {
  it('promotes and demotes headings, alone or with their subtree', () => {
    const d = doc('# T\n## A\n### A1\n## B');
    expect(shiftLevel(d, at(1, 3), 1)!.lines).toEqual(doc('# T\n### A\n### A1\n## B'));
    expect(shiftLevel(d, at(1, 3), 1, true)!.lines).toEqual(doc('# T\n### A\n#### A1\n## B'));
    expect(shiftLevel(d, at(1, 3), 1)!.cursor).toEqual(at(1, 4));
    expect(shiftLevel(d, at(0), -1)).toBeNull();
  });

  it('indents an item under its previous sibling and outdents it back', () => {
    const d = doc('- a\n- b\n  - b1\n- c');
    const r = shiftLevel(d, at(1, 2), 1)!;
    expect(r.lines).toEqual(doc('- a\n  - b\n    - b1\n- c'));
    expect(r.cursor).toEqual(at(1, 4));
    expect(shiftLevel(r.lines, at(1), -1)!.lines).toEqual(d);
    expect(shiftLevel(d, at(0), 1)).toBeNull(); // first item
    expect(shiftLevel(d, at(0), -1)).toBeNull(); // top level
  });

  it('renumbers ordered lists after structure changes', () => {
    const d = doc('1. a\n2. b\n3. c');
    expect(shiftLevel(d, at(1), 1)!.lines).toEqual(doc('1. a\n   1. b\n2. c'));
    expect(moveNode(d, at(0), 1)!.lines).toEqual(doc('1. b\n2. a\n3. c'));
    expect(insertSibling(d, at(0), 1)!.lines).toEqual(doc('1. a\n2. \n3. b\n4. c'));
  });

  it('moves subtrees past their siblings, keeping separators in place', () => {
    const d = doc('# T\n\n## A\n\na\n\n## B\nb\n\n## C');
    const r = moveNode(d, at(2), 1)!;
    expect(r.lines).toEqual(doc('# T\n\n## B\nb\n\n## A\n\na\n\n## C'));
    expect(r.cursor).toEqual(at(5));
    expect(moveNode(r.lines, at(5), -1)!.lines).toEqual(d);
    expect(moveNode(d, at(9), 1)).toBeNull();
  });

  it('moves items with their children', () => {
    const d = doc('- a\n  - a1\n- b');
    const r = moveNode(d, at(1, 4), 1); // a1 has no next sibling
    expect(r).toBeNull();
    expect(moveNode(d, at(0), 1)!.lines).toEqual(doc('- b\n- a\n  - a1'));
    expect(moveNode(d, at(2), -1)!).toEqual({ lines: doc('- b\n- a\n  - a1'), cursor: at(0) });
  });

  it('moves a plain line', () => {
    expect(moveNode(doc('x\ny'), at(0), 1)!.lines).toEqual(doc('y\nx'));
  });

  it('inserts sibling items and headings', () => {
    const items = doc('- [x] a\n  more\n- b');
    expect(insertSibling(items, at(0), 1)).toEqual({ lines: doc('- [x] a\n  more\n- [ ] \n- b'), cursor: at(2, 6) });
    expect(insertSibling(items, at(2), -1)!.lines).toEqual(doc('- [x] a\n  more\n- \n- b'));
    const hs = doc('## A\ntext\n\n## B');
    expect(insertSibling(hs, at(1), 1)).toEqual({ lines: doc('## A\ntext\n\n## \n\n## B'), cursor: at(3, 3) });
    expect(insertSibling(hs, at(3), -1)).toEqual({ lines: doc('## A\ntext\n\n## \n\n## B'), cursor: at(3, 3) });
  });

  it('toggles checkboxes', () => {
    expect(toggleCheckbox(doc('- [ ] a'), at(0))!.lines).toEqual(['- [x] a']);
    expect(toggleCheckbox(doc('  1. [X] a'), at(0))!.lines).toEqual(['  1. [ ] a']);
    expect(toggleCheckbox(doc('- a'), at(0))).toBeNull();
    expect(toggleCheckbox(doc('- a'), at(0, 2), true)).toEqual({ lines: ['- [ ] a'], cursor: at(0, 6) });
  });

  it('cycles bullets over the whole list, re-indenting children', () => {
    const d = doc('- a\n  - x\n- b');
    const r = cycleBullet(d, at(2))!;
    expect(r.lines).toEqual(doc('+ a\n  - x\n+ b'));
    const ordered = cycleBullet(cycleBullet(r.lines, at(0))!.lines, at(0))!;
    expect(ordered.lines).toEqual(doc('1. a\n   - x\n2. b'));
    expect(cycleBullet(cycleBullet(ordered.lines, at(0))!.lines, at(0))!.lines).toEqual(d);
  });

  it('toggles headings', () => {
    const d = doc('## S\n- item\n\ntext');
    expect(toggleHeading(d, at(1))!.lines).toEqual(doc('## S\n### item\n\ntext'));
    expect(toggleHeading(d, at(3))!.lines).toEqual(doc('## S\n- item\n\n### text'));
    expect(toggleHeading(d, at(0))!.lines).toEqual(doc('S\n- item\n\ntext'));
    expect(toggleHeading(doc('- item\nlazy'), at(1))).toBeNull(); // part of the item
  });
});
