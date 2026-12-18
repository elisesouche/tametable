// End-to-end test of navigation and saving: search hits and `[[id#heading]]`
// links opening at their line, templates for new records, the journal,
// saving while switching or renaming, deleting the open record, which-key's
// DEL, and the server refusing other sites. It writes notes in the vault, so
// run it on a throwaway vault:
//
//   tametable init target/nav-N
//   tametable serve target/nav-N --port 7714 &
//   CHROMIUM=$(nix build nixpkgs#chromium --no-link --print-out-paths)/bin/chromium
//   node web/e2e/navigation.mjs "$CHROMIUM" target/nav-N http://127.0.0.1:7714/
//
// Exit code 0 = all checks passed.
import { chromium } from 'playwright-core';
import fs from 'node:fs';
import http from 'node:http';
import path from 'node:path';

const [exe, vault, url] = process.argv.slice(2);
if (!exe || !vault || !url) {
  console.error('usage: node navigation.mjs <chromium> <vault> <url>');
  process.exit(2);
}
const file = (p) => path.join(vault, p);
const read = (p) => fs.readFileSync(file(p), 'utf8');
const filler = Array.from({ length: 60 }, (_, i) => `Ligne ${i + 1}.`).join('\n\n');
fs.writeFileSync(
  file('notes/longue.md'),
  `---\ntitle: Longue\n---\n\n${filler}\n\n## Deuxième partie\n\nLe mot zibeline est ici.\n`,
);
fs.writeFileSync(file('notes/renvoi.md'), '---\ntitle: Renvoi\n---\n\nVoir [[longue#deuxieme-partie]].\n');
fs.mkdirSync(file('.tametable/templates'), { recursive: true });
fs.writeFileSync(file('.tametable/templates/item.md'), '---\ntitle: x\nowner: []\n---\n\n# {{title}}\n\n## Origine\n');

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

const view = () => 'document.querySelector(".cm-content").cmTile.root.view';
const curLine = () =>
  page.evaluate(`(() => { const v = ${view()}; return v.state.doc.lineAt(v.state.selection.main.head).text; })()`);
const atEnd = () => page.evaluate(`(() => { const v = ${view()}; return v.state.selection.main.head === v.state.doc.length; })()`);
const id = () => page.textContent('header .id');
const waitId = (want) =>
  page.waitForFunction((w) => document.querySelector('header .id')?.textContent === w, want, { timeout: 5000 });
const normal = async () => {
  await page.click('.cm-content');
  await page.keyboard.press('Escape');
};
const leader = async (...keys) => {
  await page.keyboard.press('Space');
  for (const k of keys) await page.keyboard.press(k);
};
const palette = async (text) => {
  await page.waitForSelector('.palette input');
  await page.keyboard.type(text);
  await sleep(400); // search mode is debounced
  await page.keyboard.press('Enter');
};
const go = async (id) => {
  await page.evaluate((i) => (location.hash = '#' + i), id);
  await waitId(id);
};

await sleep(800); // the watcher picks the notes up
await page.goto(url + "#longue");
await waitId('longue');

await step('search hit opens at its line', async () => {
  await go('renvoi');
  await normal();
  await leader('s', 's');
  await palette('zibeline');
  await waitId('longue');
  await sleep(200);
  check('cursor on the hit', (await curLine()) === 'Le mot zibeline est ici.', await curLine());
});

await step('[[id#heading]] lands on the heading', async () => {
  await go('renvoi');
  await normal();
  await page.keyboard.press('G');
  await page.keyboard.press('k'); // the file ends with a newline
  await page.keyboard.type('f['); // on the link
  await page.keyboard.type('gd');
  await waitId('longue');
  await sleep(200);
  check('cursor on the heading', (await curLine()) === '## Deuxième partie', await curLine());
  // back, then plain navigation does not jump again
  await page.keyboard.press('Control+o');
  await waitId('renvoi');
});

await step('templates', async () => {
  await normal();
  await leader('n', 'n');
  await palette('Items');
  await page.waitForFunction(() => document.querySelector('.palette .prompt')?.textContent?.includes('title'));
  await page.keyboard.type('Plume de Maât');
  await page.keyboard.press('Enter');
  await waitId('plume-de-maat');
  const t = read('items/plume-de-maat.md');
  check('new item follows its template', t.includes('owner: []') && t.includes('# Plume de Maât\n\n## Origine'), JSON.stringify(t));
});

await step('journal', async () => {
  await normal();
  await leader('n', 'j');
  await waitId('journal');
  await sleep(300);
  check('journal opens at the end', await atEnd());
  await page.keyboard.press('i');
  await page.keyboard.type('Les joueurs arrivent.');
  // again, with the text not saved yet: the editor adds nothing twice and keeps the text
  await page.keyboard.press('Escape');
  await leader('n', 'j');
  await sleep(1500);
  const t = read('notes/journal.md');
  const headings = t.split('\n').filter((l) => l.startsWith('## ')).length;
  check('one heading for today', headings === 1, JSON.stringify(t));
  check('typed text kept', t.includes('Les joueurs arrivent.'), JSON.stringify(t));
  check('no conflict banner', !(await page.$('.conflict')));
});

await step('switching right after typing loses nothing', async () => {
  await go('renvoi');
  await normal();
  await page.keyboard.press('G');
  await page.keyboard.press('o');
  await page.keyboard.type('premier');
  await sleep(720); // the autosave is on its way
  await page.keyboard.type(' second');
  await page.evaluate(() => (location.hash = '#longue'));
  await waitId('longue');
  await sleep(1200);
  check('both parts saved', read('notes/renvoi.md').includes('premier second'), JSON.stringify(read('notes/renvoi.md')));
});

await step('renaming with unsaved text', async () => {
  await go('renvoi');
  await normal();
  await page.keyboard.press('G');
  await page.keyboard.press('o');
  await page.keyboard.type('avant renommage');
  await page.keyboard.press('Escape');
  await leader('r', 'r');
  await page.waitForSelector('.palette input');
  await page.fill('.palette input', 'renvoi-bis');
  await page.keyboard.press('Enter');
  await waitId('renvoi-bis');
  await sleep(1500);
  check('text saved under the new id', read('notes/renvoi-bis.md').includes('avant renommage'), JSON.stringify(read('notes/renvoi-bis.md')));
  check('old file gone', !fs.existsSync(file('notes/renvoi.md')));
  check('no conflict banner', !(await page.$('.conflict')));
});

await step('deleting the open record', async () => {
  // a fresh page: no history to go back to
  await page.goto(url + '#plume-de-maat');
  await page.reload(); // only the hash changed: make it a fresh page
  await waitId('plume-de-maat');
  await normal();
  await leader('r', 'd');
  await page.waitForSelector('.palette input');
  await page.keyboard.type('yes');
  await page.keyboard.press('Enter');
  await waitId('campaign');
  check('moved to the campaign', (await id()) === 'campaign');
});

await step('which-key DEL', async () => {
  await normal();
  await page.keyboard.press('Space');
  await page.keyboard.press('f');
  await page.waitForFunction(() => document.querySelector('.wk .seq')?.textContent?.startsWith('SPC f'));
  await page.keyboard.press('Backspace');
  await page.waitForFunction(() => document.querySelector('.wk')?.textContent?.includes('+find'));
  check('DEL goes back to the top', true);
  await page.keyboard.press('Backspace');
  await sleep(100);
  check('DEL at the top closes', !(await page.$('.wk')));
});

/** Status of a request with these headers, sent by a client that may set them. */
const status = (method, p, headers) =>
  new Promise((resolve, reject) => {
    const u = new URL(p, url);
    const req = http.request({ host: u.hostname, port: u.port, path: u.pathname + u.search, method, headers }, (res) => {
      res.resume();
      resolve(res.statusCode);
    });
    req.on('error', reject);
    req.end(method === 'POST' ? 'x' : undefined);
  });

await step('other sites are refused', async () => {
  const host = new URL(url).host;
  check('loopback page allowed', (await status('GET', '/api/records', { host })) === 200);
  check('rebound host refused', (await status('GET', '/api/records', { host: 'evil.example' })) === 403);
  check(
    'cross-site upload refused',
    (await status('POST', '/api/record/attach?id=campaign&name=x.txt', { host, origin: 'https://evil.example' })) === 403,
  );
});

check('no page errors', errors.length === 0, JSON.stringify(errors));
await browser.close();
process.exit(failures ? 1 : 0);
