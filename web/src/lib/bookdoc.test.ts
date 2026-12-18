import { describe, expect, it } from 'vitest';
import { bookDocId, isBookDocId, lineOfPage, pageAt, pageText, parseBookDocId } from './bookdoc';

describe('book document ids', () => {
  it('round-trips', () => {
    expect(bookDocId('quintessence', 'le-feu')).toBe('book:quintessence/le-feu');
    expect(parseBookDocId('book:quintessence/le-feu')).toEqual({ book: 'quintessence', slug: 'le-feu' });
  });
  it('tells records from book documents', () => {
    expect(isBookDocId('theano')).toBe(false);
    expect(isBookDocId('police/audition')).toBe(false);
    expect(isBookDocId('book:notes')).toBe(false);
    expect(isBookDocId('book:/x')).toBe(false);
    expect(isBookDocId(null)).toBe(false);
  });
});

const doc = {
  text: 'a\nb\n\nc\n\n## d\ne\n',
  pages: [
    { loc: '4', line: 0 },
    { loc: '5', line: 3 },
    { loc: '6', line: 5 }, // empty: shares its line with 7
    { loc: '7', line: 5 },
  ],
};

describe('pages', () => {
  it('finds the page of a line', () => {
    expect(pageAt(doc.pages, 0)?.loc).toBe('4');
    expect(pageAt(doc.pages, 2)?.loc).toBe('4');
    expect(pageAt(doc.pages, 3)?.loc).toBe('5');
    // the later of two pages sharing a line
    expect(pageAt(doc.pages, 6)?.loc).toBe('7');
    expect(pageAt([], 3)).toBeNull();
  });
  it('finds the line of a page', () => {
    expect(lineOfPage(doc.pages, '5')).toBe(3);
    expect(lineOfPage(doc.pages, '99')).toBeNull();
  });
  it('slices the text of a page', () => {
    expect(pageText(doc, '4')).toBe('a\nb');
    expect(pageText(doc, '5')).toBe('c');
    expect(pageText(doc, '6')).toBe('');
    expect(pageText(doc, '7')).toBe('## d\ne');
    expect(pageText(doc, '9')).toBe('');
  });
});
