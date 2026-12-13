// Inline images under their Markdown line, and a dimmed frontmatter block.
import { RangeSetBuilder, StateField, type EditorState, type Extension } from '@codemirror/state';
import { Decoration, EditorView, WidgetType, type DecorationSet } from '@codemirror/view';
import { fileUrl } from '../api';
import { IMAGE, isImage, joinPath } from '../links';

class ImageWidget extends WidgetType {
  constructor(readonly src: string) {
    super();
  }
  eq(o: ImageWidget) {
    return o.src === this.src;
  }
  toDOM() {
    const d = document.createElement('div');
    d.className = 'cm-inline-image';
    const img = document.createElement('img');
    img.src = this.src;
    img.loading = 'lazy';
    d.appendChild(img);
    return d;
  }
}

function frontmatterEnd(state: EditorState): number {
  const doc = state.doc;
  if (doc.lines < 2 || doc.line(1).text.trim() !== '---') return 0;
  for (let i = 2; i <= doc.lines; i++) {
    const t = doc.line(i).text.trim();
    if (t === '---' || t === '...') return i;
  }
  return 0;
}

function build(state: EditorState, dir: () => string): DecorationSet {
  const b = new RangeSetBuilder<Decoration>();
  const fmEnd = frontmatterEnd(state);
  for (let i = 1; i <= state.doc.lines; i++) {
    const line = state.doc.line(i);
    if (i <= fmEnd) {
      b.add(line.from, line.from, Decoration.line({ class: 'cm-frontmatter' }));
      continue;
    }
    for (const m of line.text.matchAll(IMAGE)) {
      const target = m[1] ?? m[2];
      if (!target || /^[a-z]+:/i.test(target) || !isImage(target)) continue;
      const src = fileUrl(joinPath(dir(), decodeURI(target)));
      b.add(line.to, line.to, Decoration.widget({ widget: new ImageWidget(src), side: 1, block: true }));
      break; // one preview per line keeps block widgets ordered
    }
  }
  return b.finish();
}

/** `dir` is the vault directory of the open record, for relative images. */
export function decor(dir: () => string): Extension {
  return StateField.define<DecorationSet>({
    create: (s) => build(s, dir),
    update: (d, tr) => (tr.docChanged ? build(tr.state, dir) : d),
    provide: (f) => EditorView.decorations.from(f),
  });
}
