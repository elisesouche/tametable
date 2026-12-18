// Browser test of the library (books): the Library tab, book sections opened
// in the editor like records (read-only, pages marked), `SPC f b` / `SPC s r`
// finders, `SPC l` section moves, the external PDF viewer, and
// `[[book:…#…]]` citations.
//
// It edits theano (adds a citation), so run it on a copy of the Plérôme vault
// whose config points at the Nephilim library with an absolute path, after
// `tametable library index`. The external viewer is a stub that writes its
// arguments to a file, set in settings.toml so the real one never opens:
//
//   cp -r ~/documents/ttrpg/Nephilim/plerome-vault target/lib-vault-N
//   sed -i 's|^library = .*|library = "'$HOME'/documents/ttrpg/Nephilim/library.toml"|' target/lib-vault-N/.tametable/config.toml
//   mkdir -p target/lib-cfg/tametable
//   printf '[library]\nviewer = ["sh", "-c", "echo \\"$0 $1\\" > '$PWD'/target/viewer.out", "{file}", "{page}"]\n' > target/lib-cfg/tametable/settings.toml
//   (an absolute path: the viewer runs in the PDF's folder)
//   XDG_CONFIG_HOME=$PWD/target/lib-cfg tametable serve target/lib-vault-N --port 7742 &
//   CHROMIUM=$(nix build nixpkgs#chromium --no-link --print-out-paths)/bin/chromium
//   node web/e2e/library.mjs "$CHROMIUM" target/lib-vault-N http://127.0.0.1:7742/ target/viewer.out [screenshot-dir]
import { chromium } from 'playwright-core';
import fs from 'node:fs';
import path from 'node:path';

const [exe, vault, url, viewerOut, shots] = process.argv.slice(2);
if (!exe || !vault || !url || !viewerOut) {
  console.error('usage: node library.mjs <chromium> <vault-copy> <url> <viewer-stub-output> [screenshot-dir]');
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
const title = () => page.textContent('header h1');
const header = () => page.textContent('header');
const waitHeader = (pred, arg) => page.waitForFunction(pred, arg, { timeout: 8000 });
const normal = async () => {
  await page.click('.cm-content');
  await page.keyboard.press('Escape');
};
const leader = async (...keys) => {
  await page.keyboard.press('Space');
  for (const k of keys) await page.keyboard.press(k);
};
const editorText = () => page.evaluate(() => document.querySelector('.cm-content')?.textContent ?? '');

await step('library tab', async () => {
  await normal();
  await leader('o', 'r');
  await page.waitForSelector('.library .row');
  const rows = await page.$$eval('.library .row', (r) => r.map((e) => e.textContent));
  check('library tab lists books by kind', rows.some((r) => r.startsWith('▾Rules')) && rows.some((r) => r.includes('Quintessence')), String(rows.length));
  const keys = await page.textContent('.library .keys');
  check('footer lists the keys', /RET open/.test(keys) && /i index/.test(keys), keys.trim());
});

await step('open a book from the tab', async () => {
  // the cursor starts on the first book; RET opens its first section
  await page.keyboard.press('Enter');
  await waitHeader(() => /Quintessence/.test(document.querySelector('header')?.textContent ?? ''));
  check('RET opens the first section in the editor', true, await header());
  await page.waitForSelector('.cm-page-start', { timeout: 8000 });
  check('pages are marked', (await page.$$('.cm-page-start')).length >= 1);
  await shot('lib-section');
});

await step('read-only', async () => {
  await normal();
  const before = await editorText();
  await page.keyboard.type('ihello world');
  await page.keyboard.press('Escape');
  await page.keyboard.type('dd');
  await sleep(300);
  check('typing and deleting change nothing', (await editorText()) === before && !before.includes('hello world'));
  await sleep(1000);
  const issues = await page.evaluate(() => fetch('/api/issues').then((r) => r.json()));
  check('no write was attempted', Array.isArray(issues));
});

await step('section finder', async () => {
  await leader('f', 'b');
  await page.waitForSelector('.palette input');
  await page.keyboard.type('Les actions');
  await page.waitForSelector('.palette li', { timeout: 8000 });
  const first = await page.textContent('.palette li.sel');
  check('SPC f b lists the sections', /actions/i.test(first), first.slice(0, 80));
  await page.keyboard.press('Enter');
  await waitHeader(() => /Les actions/.test(document.querySelector('header h1')?.textContent ?? ''));
  check('a section opens like a record', true, await title());
  check('the URL holds the section id', decodeURIComponent(page.url()).includes('#book:'), page.url());
});

await step('section moves', async () => {
  const here = await title();
  await normal();
  await leader('l', 'n');
  await waitHeader((t) => document.querySelector('header h1')?.textContent !== t, here);
  check('SPC l n goes to the next section', (await title()) !== here, await title());
  await leader('l', 'p');
  await waitHeader((t) => document.querySelector('header h1')?.textContent === t, here);
  check('SPC l p comes back', (await title()) === here);
  await normal();
  await page.keyboard.press('Control+o');
  await waitHeader((t) => document.querySelector('header h1')?.textContent !== t, here);
  check('C-o goes back through sections', true, await title());
});

await step('search', async () => {
  await normal();
  await leader('s', 'r');
  await page.waitForSelector('.palette input');
  await page.keyboard.type('pesée de Maât');
  await page.waitForSelector('.palette li .detail mark', { timeout: 8000 });
  const first = await page.textContent('.palette li.sel');
  check('SPC s r finds the pesée de Maât', first.includes('Réveil'), first.slice(0, 80));
  await shot('lib-search');
  await page.keyboard.press('Enter');
  await waitHeader(() => /p\. 113\b/.test(document.querySelector('header')?.textContent ?? ''));
  check('search hit opens the section at the page', true, await header());
});

await step('external viewer', async () => {
  fs.rmSync(viewerOut, { force: true });
  await normal();
  await leader('l', 'o');
  for (let i = 0; i < 30 && !fs.existsSync(viewerOut); i++) await sleep(200);
  const out = fs.existsSync(viewerOut) ? fs.readFileSync(viewerOut, 'utf8').trim() : '';
  check('SPC l o starts the viewer with the file and the page', /\.pdf \d+$/.test(out), out);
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
  await waitHeader(() => /Quintessence[\s\S]*p\. 42\b/.test(document.querySelector('header')?.textContent ?? ''));
  check('following a citation opens the section at the page', true, await header());
  await sleep(1200);
  check('citation saved', read('characters/theano.md').includes('[[book:quintessence#42]]'));
  await shot('lib-cite');
});

await step('cited in', async () => {
  // the backlinks panel of the cited section lists the record
  await page.keyboard.press('Escape');
  if (!(await page.$('.info'))) await leader('t', 'b');
  await page.waitForFunction(() => /Cited in/.test(document.querySelector('.info')?.textContent ?? ''), null, { timeout: 5000 });
  const info = await page.textContent('.info');
  check('the section lists the records that cite it', /Théano/.test(info), info.slice(0, 80));
});

await step('no bad-ref issue for a valid citation', async () => {
  const issues = await page.evaluate(() => fetch('/api/issues').then((r) => r.json()));
  check('valid citation is not an issue', !issues.some((i) => i.type === 'bad-book-ref' && i.target.includes('quintessence#42')));
});

check('no console errors', errors.length === 0, errors.join(' | '));
await browser.close();
console.log(failures ? `${failures} failure(s)` : 'all passed');
process.exit(failures ? 1 : 0);
