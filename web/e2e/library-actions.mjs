// Browser test of the Library tab's actions (footer keys): `i` index, `e`
// enrich (stage menu, dry-run estimate, run, job log), the glossary filled
// by the run, `x` to hide the log.
//
// It must never reach the real `claude` nor your real library: run the
// server with a settings.toml whose [llm] command is a fake (see
// crates/tametable-library/tests/enrich.rs for one), on a vault copy whose
// `library` points at a throwaway library with a one-book scan:
//
//   XDG_CONFIG_HOME=<dir with tametable/settings.toml> tametable serve <vault-copy> --port 7746 &
//   node web/e2e/library-actions.mjs "$CHROMIUM" http://127.0.0.1:7746/ <throwaway library dir>
import { chromium } from 'playwright-core';
import fs from 'node:fs';
import path from 'node:path';

const [exe, url, libDir] = process.argv.slice(2);
if (!exe || !url || !libDir) {
  console.error('usage: node library-actions.mjs <chromium> <url> <throwaway library dir>');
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
const keys = () => page.textContent('.browse .keys');
const waitText = (sel, re, timeout = 10000) =>
  page.waitForFunction(([s, r]) => new RegExp(r).test(document.querySelector(s)?.textContent ?? ''), [sel, re.source], { timeout });

await page.click('.cm-content');
await page.keyboard.press('Escape');
for (const k of ['Space', 'o', 'r']) await page.keyboard.press(k);
await page.waitForSelector('.library .row');

await step('footer lists the actions', async () => {
  const k = await keys();
  check('footer lists the actions', /i index/.test(k) && /e enrich this book/.test(k), k.trim());
});

await step('index', async () => {
  await page.keyboard.press('i');
  await waitText('.browse .pane', /books, \d+ pages/);
  check('i indexes, with a log', true, (await page.textContent('.browse .pane')).trim().split('\n').at(-1));
});

await step('enrich', async () => {
  await page.keyboard.press('e');
  await waitText('.browse .keys', /Enrich Effet RK \(scan\):.*r repair pages/);
  check('e opens the stage menu', true);
  await page.keyboard.press('a');
  await waitText('.browse .pane', /2 call\(s\)/);
  check('a estimates (dry run)', /RET run/.test(await keys()), (await page.textContent('.browse .pane')).trim().split('\n')[0]);
  check('the dry run wrote nothing', !fs.existsSync(path.join(libDir, 'library/rk')));
  await page.keyboard.press('Enter');
  await waitText('.browse .pane', /done, 0 failed/, 30000);
  const pane = await page.textContent('.browse .pane');
  check('RET runs all stages', /4 done/.test(pane), pane.trim().split('\n').at(-1));
  const d = path.join(libDir, 'library/rk');
  check('files written', ['repaired/p0001.md', 'sections.json', 'entities.json'].every((f) => fs.existsSync(path.join(d, f))));
});

await step('glossary', async () => {
  await page.keyboard.press('G');
  await page.keyboard.press('Tab');
  await waitText('.library .list', /Agartha/);
  check('the glossary shows the new entity', true);
});

await step('hide the log', async () => {
  await page.keyboard.press('x');
  await page.waitForFunction(() => !document.querySelector('.browse .pane'));
  check('x hides the log', true);
});

check('no console errors', errors.length === 0, errors.join(' | '));
await browser.close();
console.log(failures ? `${failures} failure(s)` : 'all passed');
process.exit(failures ? 1 : 0);
