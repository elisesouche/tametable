// Page markers in a book section: the first line of every page gets its page
// label in the right margin (`p. 42`, the printed number).
import { StateField, type Extension } from '@codemirror/state';
import { Decoration, EditorView } from '@codemirror/view';
import { locLabel } from '../links';
import type { PageMark } from '../types';

export function pageMarkers(pages: PageMark[], pageOffset: number): Extension {
  return StateField.define({
    create(state) {
      // two pages on one line (an empty page): the later one is the one shown
      const byLine = new Map<number, string>();
      for (const p of pages) if (p.line < state.doc.lines) byLine.set(p.line, locLabel(p.loc, pageOffset));
      const ranges = [...byLine]
        .sort((a, b) => a[0] - b[0])
        .map(([line, label]) =>
          Decoration.line({ class: 'cm-page-start', attributes: { 'data-page': label } }).range(state.doc.line(line + 1).from),
        );
      return Decoration.set(ranges);
    },
    update: (v) => v, // a book section is never edited
    provide: (f) => EditorView.decorations.from(f),
  });
}
