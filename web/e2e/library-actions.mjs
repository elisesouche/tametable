// Browser test of the Library tab's index keys (footer): `i` index with its
// log, `x` to hide the log.
//
// Run it on a vault copy whose `library` points at a throwaway library with
// one text book, so nothing real is re-indexed:
//
//   tametable serve <vault-copy> --port 7746 &
//   node web/e2e/library-actions.mjs "$CHROMIUM" http://127.0.0.1:7746/
import { chromium } from 'playwright-core';

const [exe, url] = process.argv.slice(2);
if (!exe || !url) {
  console.error('usage: node library-actions.mjs <chromium> <url>');
  process.exit(2);
}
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
await page.goto(url);
await page.waitForSelector('header h1');
const waitText = (sel, re, timeout = 15000) =>
  page.waitForFunction(([s, r]) => new RegExp(r).test(document.querySelector(s)?.textContent ?? ''), [sel, re.source], { timeout });

await page.click('.cm-content');
await page.keyboard.press('Escape');
for (const k of ['Space', 'o', 'r']) await page.keyboard.press(k);
await page.waitForSelector('.library .row');

await step('footer lists the keys', async () => {
  const k = await page.textContent('.library .keys');
  check('footer lists the index keys', /i index/.test(k) && /I re-extract/.test(k), k.trim());
  check('no enrich key is left', !/enrich/i.test(k));
});

await step('index', async () => {
  await page.keyboard.press('i');
  await page.waitForSelector('.library .pane', { timeout: 10000 });
  await waitText('.library .pane', /books|done|pages/);
  check('i indexes, with a log', true, (await page.textContent('.library .pane')).trim().split('\n').at(-1));
});

await step('hide the log', async () => {
  await waitText('.library .keys', /x hide log/);
  await page.keyboard.press('x');
  await page.waitForFunction(() => !document.querySelector('.library .pane'));
  check('x hides the log', true);
});

check('no console errors', errors.length === 0, errors.join(' | '));
await browser.close();
console.log(failures ? `${failures} failure(s)` : 'all passed');
process.exit(failures ? 1 : 0);
