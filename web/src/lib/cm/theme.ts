import { HighlightStyle, syntaxHighlighting } from '@codemirror/language';
import { EditorView } from '@codemirror/view';
import { tags as t } from '@lezer/highlight';

export const theme = EditorView.theme(
  {
    '&': { height: '100%', color: 'var(--fg)', backgroundColor: 'var(--bg)', fontSize: '18px' },
    '.cm-scroller': { fontFamily: 'var(--font-text)', lineHeight: '1.6', padding: '0 0 40vh' },
    '.cm-content': { maxWidth: '46rem', margin: '0 auto', padding: '1rem 1.5rem', caretColor: 'var(--cursor)' },
    '.cm-gutters': { display: 'none' },
    '&.cm-focused': { outline: 'none' },
    '.cm-activeLine': { backgroundColor: 'transparent' },
    '.cm-selectionBackground, &.cm-focused .cm-selectionBackground': { backgroundColor: 'var(--sel) !important' },
    '.cm-fat-cursor': { background: 'var(--cursor) !important', color: 'var(--bg) !important' },
    '&:not(.cm-focused) .cm-fat-cursor': { background: 'none !important', outline: 'solid 1px var(--cursor) !important' },
    '.cm-cursor': { borderLeftColor: 'var(--cursor)' },
    '.cm-matchingBracket': { backgroundColor: 'var(--completion)', outline: 'none' },
    '.cm-panels': { background: 'var(--bg-alt)', color: 'var(--fg)', borderTop: '1px solid var(--border)' },
    '.cm-tooltip': { background: 'var(--bg-alt)', border: '1px solid var(--border)' },
    '.cm-tooltip-autocomplete ul li[aria-selected]': { background: 'var(--completion)', color: 'var(--fg)' },
    '.cm-completionDetail': { color: 'var(--muted)', marginLeft: '1em', fontStyle: 'normal' },
    // link previews (hover, or K)
    '.tt-preview': {
      maxWidth: '30rem', maxHeight: '20rem', overflow: 'hidden', padding: '.45rem .7rem',
      fontSize: '13px', lineHeight: '1.45', color: 'var(--fg)',
    },
    '.tt-preview-head': { display: 'flex', gap: '.6em', alignItems: 'baseline', marginBottom: '.25rem' },
    '.tt-preview-kind, .tt-preview-meta, .tt-preview-empty': { color: 'var(--muted)', fontSize: '12px' },
    '.tt-preview-meta': { marginBottom: '.25rem' },
    '.tt-preview-h': { fontWeight: '700', color: 'var(--h3)', marginTop: '.2rem' },
    '.tt-preview-line': { whiteSpace: 'pre-wrap', overflowWrap: 'anywhere' },
    // org's "..." after a folded heading or item
    '.cm-foldPlaceholder': {
      background: 'none', border: 'none', color: 'var(--muted)', margin: '0 0 0 .3em', padding: '0', cursor: 'pointer',
    },
  },
  { dark: false },
);

export const highlight = syntaxHighlighting(
  HighlightStyle.define([
    { tag: t.heading1, fontSize: '1.45em', fontWeight: '700', color: 'var(--h1)' },
    { tag: t.heading2, fontSize: '1.25em', fontWeight: '700', color: 'var(--h2)' },
    { tag: t.heading3, fontSize: '1.1em', fontWeight: '700', color: 'var(--h3)' },
    { tag: [t.heading4, t.heading5, t.heading6], fontWeight: '700', color: 'var(--h3)' },
    { tag: t.emphasis, fontStyle: 'italic' },
    { tag: t.strong, fontWeight: '700' },
    { tag: t.strikethrough, textDecoration: 'line-through' },
    { tag: [t.link, t.url], color: 'var(--link)' },
    { tag: t.monospace, fontFamily: 'var(--font-mono)', color: 'var(--code)' },
    { tag: [t.processingInstruction, t.meta, t.contentSeparator], color: 'var(--muted)' },
    { tag: t.quote, color: 'var(--muted)', fontStyle: 'italic' },
  ]),
);
