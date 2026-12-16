import { writeFile } from 'node:fs/promises';
import { basename } from 'node:path';
import { test as base } from '@playwright/test';
import { collectPage } from './coverage-sources.mjs';

export { expect } from '@playwright/test';

const enabled = process.env.MARYPORT_COVERAGE === '1';
const sessions = new WeakMap();

// The context dependency keeps Playwright's pages open until collection ends.
// Extra browser and phone contexts are drained explicitly before they close.
export const test = enabled ? base.extend({
  uiCoverage: [async ({ context }, use, info) => {
    const session = { pages: new Set(), entries: [] };
    sessions.set(info, session);
    await use();
    if (info.status !== 'passed') return;
    if (context.pages().some(page => !session.pages.has(page))) {
      throw new Error('UI page opened without coverage');
    }
    await Promise.all([...session.pages].map(finish));
    const id = `${basename(info.file)} | ${info.title}`;
    const { entries } = session;
    if (!entries.length) throw new Error('Missing UI coverage');
    await writeFile(info.outputPath('ui-coverage.json'), JSON.stringify({ id, entries }), { mode: 0o600 });
  }, { auto: true }],
}) : base;

async function finish(page) {
  const session = sessions.get(test.info());
  if (!session.pages.delete(page)) return;
  const [js, css] = await Promise.all([page.coverage.stopJSCoverage(), page.coverage.stopCSSCoverage()]);
  const entries = collectPage(js, css);
  const names = new Set(entries.map(entry => entry.url));
  const expected = names.has('accessory.js')
    ? ['accessory.js', 'accessory.css']
    : ['monitor.js', 'monitor.css', 'layout-audio.js'];
  for (const name of expected) {
    if (!names.has(name)) throw new Error(`Missing UI coverage for ${name}`);
  }
  session.entries.push(...entries);
}

// Save the outgoing document before Chromium discards it. Await both collectors
// before each navigation so inline startup code and styles are included.
async function start(page) {
  await finish(page);
  await Promise.all([page.coverage.startJSCoverage(), page.coverage.startCSSCoverage()]);
  sessions.get(test.info()).pages.add(page);
}

export async function visit(page, url) {
  if (enabled) await start(page);
  return page.goto(url);
}

export async function reload(page) {
  if (enabled) await start(page);
  return page.reload();
}

export async function closePage(page) {
  try {
    if (enabled) await finish(page);
  } finally {
    await page.close();
  }
}

export async function closeContext(context) {
  try {
    if (enabled) await Promise.all(context.pages().map(finish));
  } finally {
    await context.close();
  }
}
