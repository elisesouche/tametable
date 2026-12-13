// End-to-end smoke test of the real UI against a running `tametable serve`.
//
// It MUTATES the vault (edits theano, creates a place, renames police), so
// always run it on a throwaway copy of an imported Plérôme vault:
//
//   tametable import-org ~/documents/ttrpg/Nephilim/plerome --out /tmp/tt-e2e-N
//   tametable serve /tmp/tt-e2e-N --port 7712 &
//   CHROMIUM=$(nix build nixpkgs#chromium --no-link --print-out-paths)/bin/chromium
//   node web/e2e/smoke.mjs "$CHROMIUM" /tmp/tt-e2e-N http://127.0.0.1:7712/ [screenshot-dir]
//
// The checks assume records from Plérôme: theano, acte2-pistes, police,
// encheres, retour-a-la-demeure. Exit code 0 = all checks passed.
import { chromium } from 'playwright-core';
import fs from 'node:fs';
import path from 'node:path';

const [exe, vault, url, shots] = process.argv.slice(2);
if (!exe || !vault || !url) {
  console.error('usage: node smoke.mjs <chromium> <vault-copy> <url> [screenshot-dir]');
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

const browser = await chromium.launch({ executablePath: exe, args: ['--no-sandbox'] });
const page = await browser.newPage({ viewport: { width: 1500, height: 900 } });
const errors = [];
page.on('pageerror', (e) => errors.push(e.message));
page.on(
  'console',
  (m) => m.type() === 'error' && !/tile\.openstreetmap|ERR_|Failed to load resource/.test(m.text()) && errors.push(m.text()),
);
await page.goto(url);
await page.waitForSelector('header h1');
const h1 = () => page.textContent('header h1');
const waitTitle = (pred, arg) => page.waitForFunction(pred, arg, { timeout: 5000 });
const normal = async () => {
  await page.click('.cm-content');
  await page.keyboard.press('Escape');
};
const leader = async (...keys) => {
  await page.keyboard.press('Space');
  for (const k of keys) await page.keyboard.press(k);
};
check('opens campaign', (await h1()).length > 0, await h1());

await step('finder', async () => {
  await normal();
  await page.keyboard.press('Space');
  await page.waitForSelector('.wk');
  check('which-key shows', (await page.textContent('.wk')).includes('+find'));
  await page.keyboard.press('Space');
  await page.waitForSelector('.palette input');
  await page.keyboard.type('theano');
  await page.keyboard.press('Enter');
  await waitTitle(() => document.querySelector('header h1')?.textContent?.includes('Théano'));
  check('finder opens Théano', true, await h1());
});

await step('links', async () => {
  await page.evaluate(() => (location.hash = '#acte2-pistes'));
  await waitTitle(() => document.querySelector('header h1')?.textContent?.toLowerCase().includes('piste'));
  await sleep(300);
  const wl = await page.$$eval('.cm-wl', (els) => els.map((e) => e.textContent));
  check('wikilink concealed as title', wl.length > 0, JSON.stringify(wl));
  const before = await h1();
  await page.dispatchEvent('.cm-wl', 'mousedown');
  await waitTitle((b) => document.querySelector('header h1')?.textContent !== b, before);
  check('click follows link', true, await h1());
  await normal();
  await page.keyboard.press('Control+o');
  await waitTitle((b) => document.querySelector('header h1')?.textContent === b, before);
  check('C-o goes back', true);
});

check('graph rendered', !(await page.$('.graph + .empty')));
const rows = await page.$$eval('.row', (r) => r.length);
check('tree lists records', rows > 30, String(rows));

await step('edit + autosave', async () => {
  await page.evaluate(() => (location.hash = '#theano'));
  await waitTitle(() => document.querySelector('header h1')?.textContent?.includes('Théano'));
  await normal();
  await page.keyboard.type('Go');
  await page.keyboard.type('Ajout depuis le navigateur [[pol');
  await page.waitForSelector('.cm-tooltip-autocomplete');
  await page.keyboard.press('Enter');
  await page.keyboard.press('Escape');
  await sleep(1500);
  const disk = read('characters/theano.md');
  check('autosave wrote file with completed link', disk.includes('Ajout depuis le navigateur [[police]]'), JSON.stringify(disk.slice(-70)));
});

await step('external edit', async () => {
  fs.writeFileSync(path.join(vault, 'characters/theano.md'), read('characters/theano.md') + '\nLigne externe.\n');
  await page.waitForFunction(() => document.querySelector('.cm-content')?.textContent?.includes('Ligne externe'), null, { timeout: 5000 });
  check('external edit reloads', true);
});

await step('conflict', async () => {
  await normal();
  await page.keyboard.type('GoMa ligne');
  fs.writeFileSync(path.join(vault, 'characters/theano.md'), read('characters/theano.md') + '\nAutre ligne externe.\n');
  await page.waitForSelector('.conflict', { timeout: 5000 });
  check('conflict banner', true);
  await page.click('text=Keep mine');
  await sleep(1200);
  check('keep mine saves', read('characters/theano.md').includes('Ma ligne'));
  await page.keyboard.press('Escape');
});

await step('new place + pin', async () => {
  await normal();
  await leader('n', 'n');
  await page.waitForSelector('.palette input');
  await page.keyboard.type('Places');
  await page.keyboard.press('Enter');
  await page.waitForFunction(() => document.querySelector('.palette .prompt')?.textContent?.includes('title'));
  await page.keyboard.type('Commissariat de Meudon');
  await page.keyboard.press('Enter');
  await waitTitle(() => document.querySelector('header h1')?.textContent === 'Commissariat de Meudon');
  check('new place file', fs.existsSync(path.join(vault, 'places/commissariat-de-meudon.md')));
  await normal();
  await leader('m', 'p');
  await page.waitForSelector('.pick');
  const box = await (await page.$('.map canvas')).boundingBox();
  await page.mouse.click(box.x + box.width / 2, box.y + box.height / 2);
  await sleep(1000);
  const t = read('places/commissariat-de-meudon.md');
  check('pin saved geo', /geo: \[[\d.-]+,[\d.-]+\]/.test(t), JSON.stringify(t));
  check('marker shown', (await page.$$('.maplibregl-marker')).length >= 1);
});

await step('rename', async () => {
  await page.evaluate(() => (location.hash = '#police'));
  await waitTitle(() => document.querySelector('header h1')?.textContent === 'Police');
  await normal();
  await leader('r', 'r');
  await page.waitForSelector('.palette input');
  await page.fill('.palette input', 'commissariat');
  await page.keyboard.press('Enter');
  await sleep(1000);
  check(
    'rename rewrote links',
    read('characters/theano.md').includes('[[commissariat]]') && read('scenes/retour-a-la-demeure.md').includes('"commissariat"'),
  );
  check('editor follows renamed record', (await page.textContent('header .id')) === 'commissariat');
});

if (shots) {
  await page.evaluate(() => (location.hash = '#encheres'));
  await sleep(1500);
  await page.screenshot({ path: path.join(shots, 'encheres.png') });
}
check('no page errors', errors.length === 0, JSON.stringify(errors));
await browser.close();
process.exit(failures ? 1 : 0);
