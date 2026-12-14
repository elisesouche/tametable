// Browser test of the library (books): the Library tab, the PDF and text
// reader, `SPC s r` search, and `[[book:…#…]]` citations in the editor.
//
// It edits theano (adds a citation), so run it on a copy of the Plérôme vault
// whose config points at the Nephilim library with an absolute path, after
// `tametable library index`:
//
//   cp -r ~/documents/ttrpg/Nephilim/plerome-vault target/lib-vault-N
//   sed -i 's|^library = .*|library = "'$HOME'/documents/ttrpg/Nephilim/library.toml"|' target/lib-vault-N/.tametable/config.toml
//   tametable serve target/lib-vault-N --port 7742 &
//   CHROMIUM=$(nix build nixpkgs#chromium --no-link --print-out-paths)/bin/chromium
//   node web/e2e/library.mjs "$CHROMIUM" target/lib-vault-N http://127.0.0.1:7742/ [screenshot-dir]
import { chromium } from 'playwright-core';
import fs from 'node:fs';
import path from 'node:path';

const [exe, vault, url, shots] = process.argv.slice(2);
if (!exe || !vault || !url) {
  console.error('usage: node library.mjs <chromium> <vault-copy> <url> [screenshot-dir]');
  process.exit(2);
}
const read = (p) => fs.readFileSync(path.join(vault, p), 'utf8');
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
const shot = async (name) => shots && (await page.screenshot({ path: path.join(shots, `${name}.png`) }));

const browser = await chromium.launch({ executablePath: exe, args: ['--no-sandbox'] });
const context = await browser.newContext({ viewport: { width: 1500, height: 900 } });
await context.grantPermissions(['clipboard-read', 'clipboard-write']);
const page = await context.newPage();
const errors = [];
page.on('pageerror', (e) => errors.push(e.message));
page.on(
  'console',
  (m) => m.type() === 'error' && !/tile\.openstreetmap|ERR_|Failed to load resource/.test(m.text()) && errors.push(m.text()),
);
await page.goto(url);
await page.waitForSelector('header h1');
const header = () => page.textContent('.read header');
const waitHeader = (pred, arg) => page.waitForFunction(pred, arg, { timeout: 8000 });
const normal = async () => {
  await page.click('.cm-content');
  await page.keyboard.press('Escape');
};
const leader = async (...keys) => {
  await page.keyboard.press('Space');
  for (const k of keys) await page.keyboard.press(k);
};

await step('library tab', async () => {
  await normal();
  await leader('o', 'r');
  await page.waitForSelector('.library .row');
  const rows = await page.$$eval('.library .row', (r) => r.map((e) => e.textContent));
  check('library tab lists books by kind', rows.some((r) => r.startsWith('▾Rules')) && rows.some((r) => r.includes('Quintessence')), String(rows.length));
});

await step('read a PDF', async () => {
  // the cursor starts on the first book (Quintessence)
  await page.keyboard.press('Enter');
  await page.waitForSelector('.read .page canvas', { timeout: 15000 });
  check('PDF page rendered', true, await header());
  await page.waitForSelector('.read .page .textLayer span', { timeout: 10000 });
  check('text layer rendered', true);
  await page.keyboard.press('J');
  await waitHeader(() => /p\. 2\b/.test(document.querySelector('.read header')?.textContent ?? ''));
  check('J goes to the next page', true, await header());
  await shot('lib-pdf');
});

await step('text view', async () => {
  await page.keyboard.press('t');
  await page.waitForSelector('.read .text section[data-loc="2"]', { timeout: 8000 });
  check('t shows the text at the same page', /text/.test(await header()), await header());
  await page.keyboard.press('t');
  await page.waitForSelector('.read .page canvas');
  check('t back to the PDF', /PDF/.test(await header()));
});

await step('search', async () => {
  await leader('s', 'r');
  await page.waitForSelector('.palette input');
  await page.keyboard.type('pesée de Maât');
  await page.waitForSelector('.palette li .detail mark', { timeout: 8000 });
  const first = await page.textContent('.palette li.sel');
  check('SPC s r finds the pesée de Maât', first.includes('Réveil'), first.slice(0, 80));
  await shot('lib-search');
  await page.keyboard.press('Enter');
  await waitHeader(() => /Réveil[\s\S]*p\. 113\b/.test(document.querySelector('.read header')?.textContent ?? ''));
  check('search hit opens the reader at the page', true, await header());
});

await step('citations', async () => {
  await page.evaluate(() => (location.hash = '#theano'));
  await page.waitForFunction(() => document.querySelector('header h1')?.textContent?.includes('Théano'));
  await normal();
  await page.keyboard.type('Go');
  await page.keyboard.type('Voir [[book:quintessence#42]] ici.');
  await page.keyboard.press('Escape');
  await page.keyboard.press('k');
  await page.waitForSelector('.cm-wl-book', { timeout: 5000 });
  const label = await page.textContent('.cm-wl-book');
  check('citation concealed as title and page', label.includes('Quintessence') && label.includes('p. 42'), label);
  await page.dispatchEvent('.cm-wl-book', 'mousedown');
  await waitHeader(() => /Quintessence[\s\S]*p\. 42\b/.test(document.querySelector('.read header')?.textContent ?? ''));
  check('following a citation opens the page', true, await header());
  await sleep(1200);
  check('citation saved', read('characters/theano.md').includes('[[book:quintessence#42]]'));
  await shot('lib-cite');
});

await step('no bad-ref issue for a valid citation', async () => {
  const issues = await page.evaluate(() => fetch('/api/issues').then((r) => r.json()));
  check('valid citation is not an issue', !issues.some((i) => i.type === 'bad-book-ref' && i.target.includes('quintessence#42')));
});

check('no console errors', errors.length === 0, errors.join(' | '));
await browser.close();
console.log(failures ? `${failures} failure(s)` : 'all passed');
process.exit(failures ? 1 : 0);
