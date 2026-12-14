// Small DOM helpers shared by components.

/** `s` with the HTML special characters escaped, for building markup. */
export const escapeHtml = (s: string) => s.replace(/[&<>"']/g, (c) => `&#${c.charCodeAt(0)};`);

/** The current value of a CSS custom property of the document (theme colours). */
export const cssVar = (name: string) => getComputedStyle(document.documentElement).getPropertyValue(name).trim();
