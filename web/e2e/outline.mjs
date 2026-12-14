// End-to-end test of the org-style outline editing (folding, structure motions
// and edits) against a running `tametable serve`. It writes notes/plan.md in
// the vault, so run it on a throwaway vault:
//
//   tametable init target/outline-N
//   tametable serve target/outline-N --port 7713 &
//   CHROMIUM=$(nix build nixpkgs#chromium --no-link --print-out-paths)/bin/chromium
//   node web/e2e/outline.mjs "$CHROMIUM" target/outline-N http://127.0.0.1:7713/
//
// Exit code 0 = all checks passed.
import { chromium } from 'playwright-core';
import fs from 'node:fs';
import path from 'node:path';

const [exe, vault, url] = process.argv.slice(2);
if (!exe || !vault || !url) {
  console.error('usage: node outline.mjs <chromium> <vault> <url>');
  process.exit(2);
}
const FILE = path.join(vault, 'notes/plan.md');
const DOC = `---
title: Plan
---
# Plan

## A

texte A

- un
  - un.a
- [ ] deux
- trois

## B

texte B
`;
fs.mkdirSync(path.dirname(FILE), { recursive: true });
fs.writeFileSync(FILE, DOC);
fs.writeFileSync(path.join(vault, 'notes/autre.md'), '---\ntitle: Autre\n---\nAutre note.\n');

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
let failures = 0;
const check = (name, ok, extra = '') => {
  console.log(`${ok ? 'PASS' : 'FAIL'} ${name} ${extra}`);
  if (!ok) failures++;
};
const step = async (name, f) => {
  try {
    await f();
  } catch (e) {
    check(name, false, String(e.message).split('\n')[0]);
  }
};

const browser = await chromium.launch({ executablePath: exe, args: ['--no-sandbox'] });
const page = await browser.newPage({ viewport: { width: 1400, height: 900 } });
const errors = [];
page.on('pageerror', (e) => errors.push(e.message));
page.on('console', (m) => m.type() === 'error' && !/tile\.openstreetmap|ERR_|Failed to load resource/.test(m.text()) && errors.push(m.text()));

await page.goto(url + '#plan');
await page.waitForFunction(() => document.querySelector('.cm-content')?.textContent?.includes('texte B'), null, { timeout: 8000 });

const press = async (...keys) => {
  for (const k of keys) await page.keyboard.press(k);
  await sleep(60);
};
/** The text of the cursor line, through CodeMirror's view. */
const curLine = () =>
  page.evaluate(() => {
    const v = document.querySelector('.cm-content').cmTile.root.view;
    return v.state.doc.lineAt(v.state.selection.main.head).text;
  });
const docText = () => page.evaluate(() => document.querySelector('.cm-content').cmTile.root.view.state.doc.toString());
const placeholders = () => page.$$eval('.cm-foldPlaceholder', (e) => e.length);
const visible = (s) => page.evaluate((s) => document.querySelector('.cm-content').innerText.includes(s), s);
const saved = async () => {
  await sleep(1100);
  return fs.readFileSync(FILE, 'utf8');
};

await page.click('.cm-content');
await press('Escape', 'g', 'g');

await step('heading motions', async () => {
  await press(']', 'h');
  check(']h goes to the first heading', (await curLine()) === '# Plan', await curLine());
  await press(']', 'h');
  check(']h again: ## A', (await curLine()) === '## A');
  await press('g', 'j');
  check('gj: next sibling heading', (await curLine()) === '## B');
  await press('g', 'k');
  check('gk: previous sibling heading', (await curLine()) === '## A');
  await press('g', 'h');
  check('gh: parent heading', (await curLine()) === '# Plan');
  await press('g', 'l');
  check('gl: first child', (await curLine()) === '## A');
});

await step('local cycle', async () => {
  await press('Tab');
  check('TAB folds the section', (await placeholders()) === 1 && !(await visible('texte A')));
  await press('Tab');
  check('TAB again shows it (no sub-heading)', (await placeholders()) === 0 && (await visible('texte A')));
  await press('z', 'c');
  check('zc folds', (await placeholders()) === 1);
  await press('z', 'o');
  check('zo unfolds', (await placeholders()) === 0);
});

await step('global cycle', async () => {
  await press('Shift+Tab');
  check('S-TAB: overview', (await placeholders()) === 1 && !(await visible('## A')), await curLine());
  await press('Shift+Tab');
  check('S-TAB: contents', (await placeholders()) === 2 && (await visible('## B')) && !(await visible('texte B')));
  await press('Shift+Tab');
  check('S-TAB: show all', (await placeholders()) === 0);
  await press('z', 'M');
  check('zM folds every heading', (await placeholders()) >= 1 && !(await visible('texte A')));
  await press('z', 'R');
  check('zR unfolds all', (await placeholders()) === 0);
});

await step('move subtree', async () => {
  await press('g', 'g', ']', 'h', ']', 'h');
  await press('Tab'); // folded subtrees move folded
  await press('Alt+j');
  const t = await docText();
  check('M-j moves ## A below ## B', t.indexOf('## B') < t.indexOf('## A') && t.indexOf('- trois') > t.indexOf('## A'));
  check('the cursor follows, the fold survives', (await curLine()) === '## A' && (await placeholders()) === 1);
  await press('Alt+k');
  check('M-k moves it back', (await docText()) === DOC);
  await press('Tab');
  check('and it unfolds', (await placeholders()) === 0);
});

await step('heading levels', async () => {
  await press('Alt+l');
  check('M-l demotes', (await curLine()) === '### A');
  await press('Alt+h');
  check('M-h promotes', (await curLine()) === '## A');
});

await step('lists', async () => {
  await press('/');
  await page.keyboard.type('- un');
  await press('Enter');
  check('on the list', (await curLine()) === '- un', await curLine());
  await press('Alt+j');
  let t = await docText();
  check('M-j moves the item with its child', t.includes('- [ ] deux\n- un\n  - un.a\n- trois'), JSON.stringify(t.slice(30, 90)));
  await press('Alt+k');
  await press('g', 'j');
  check('gj: next item', (await curLine()) === '- [ ] deux');
  await press('Enter');
  check('RET toggles the checkbox', (await curLine()) === '- [x] deux');
  await press('Control+Enter');
  await page.keyboard.type('quatre');
  await press('Tab');
  check('C-RET adds an item, TAB in insert mode indents it', (await curLine()) === '  - [ ] quatre', await curLine());
  await press('Shift+Tab', 'Escape');
  check('S-TAB outdents it', (await curLine()) === '- [ ] quatre');
  const disk = await saved();
  check('saved to disk', disk.includes('- [x] deux\n- [ ] quatre\n- trois'), JSON.stringify(disk));
});

await step('leader commands', async () => {
  await press('g', 'g', 'Space', 's', 'i');
  await page.waitForSelector('.palette input');
  await page.keyboard.type('B');
  await press('Enter');
  await sleep(200);
  check('SPC s i jumps to a heading', (await curLine()) === '## B', await curLine());
  await press('/');
  await page.keyboard.type('- trois');
  await press('Enter', 'Space', 'e', '-');
  check('SPC e - cycles the bullet', (await docText()).includes('+ trois'));
});

await step('folds are kept per record', async () => {
  await press('g', 'g', ']', 'h', ']', 'h', 'Tab');
  await sleep(800);
  await page.evaluate(() => (location.hash = '#autre'));
  await page.waitForFunction(() => !document.querySelector('.cm-content')?.textContent?.includes('texte B'), null, { timeout: 5000 });
  await page.evaluate(() => (location.hash = '#plan'));
  await page.waitForFunction(() => document.querySelector('.cm-content')?.textContent?.includes('texte B'), null, { timeout: 5000 });
  await sleep(200);
  check('the fold is back', (await placeholders()) === 1 && !(await visible('texte A')));
});

check('no console errors', errors.length === 0, errors.join(' | '));
await browser.close();
console.log(failures ? `${failures} failure(s)` : 'all checks passed');
process.exit(failures ? 1 : 0);
