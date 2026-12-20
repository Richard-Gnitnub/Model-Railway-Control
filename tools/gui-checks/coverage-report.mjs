// Aggregate once, after Playwright's two workers and the JUnit checks finish.
import { appendFileSync, readFileSync, readdirSync, writeFileSync } from 'node:fs';
import { basename, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { MCR } from 'monocart-coverage-reports';
import { sourceNames } from './coverage-sources.mjs';

export function totals(files) {
  const remaining = new Set(sourceNames);
  const counts = { javascript: { covered: 0, total: 0 }, css: { covered: 0, total: 0 } };
  for (const { sourcePath, summary } of files) {
    if (!remaining.delete(sourcePath)) throw new Error('Unexpected or duplicate UI source');
    const { covered, total } = summary.lines;
    if (!Number.isSafeInteger(covered) || !Number.isSafeInteger(total)
        || total <= 0 || covered < 0 || covered > total) throw new Error('Invalid UI line counts');
    const language = sourcePath.endsWith('.css') ? 'css' : 'javascript';
    counts[language].covered += covered;
    counts[language].total += total;
  }
  if (remaining.size) throw new Error('Missing UI sources: ' + [...remaining].join(', '));
  return counts;
}

export async function mergeCoverage(report, expected, records) {
  const missing = new Set(expected);
  if (!missing.size || missing.size !== expected.length) throw new Error('Invalid UI test IDs');
  for (const { id, entries } of records) {
    if (!missing.delete(id)) throw new Error('Unexpected or duplicate UI test coverage');
    const names = new Set(entries.map(entry => entry.url));
    const ui = /^accessory(?:-coverage)?\.spec\.mjs \| /.test(id) ? 'accessory' : 'monitor';
    if (![...names].every(name => sourceNames.includes(name))
        || !names.has(ui + '.js') || !names.has(ui + '.css')
        || (ui === 'monitor' && !names.has('layout-audio.js'))) {
      throw new Error('Incomplete or unrecognised UI coverage for ' + id);
    }
    await report.add(entries);
  }
  if (missing.size) throw new Error('Missing UI tests: ' + [...missing].join(', '));
  return totals((await report.generate()).files);
}

function* results(directory) {
  for (const relative of readdirSync(directory, { recursive: true }).sort()) {
    if (basename(relative) === 'ui-coverage.json') {
      yield JSON.parse(readFileSync(join(directory, relative), 'utf8'));
    }
  }
}

export function createReport(outputDir) {
  return MCR({
    name: 'Maryport · Browser coverage', outputDir, reports: ['v8'], inline: true,
    sourcePath: path => basename(path), cleanCache: true, v8Ignore: false,
  });
}

if (import.meta.main) {
  const target = fileURLToPath(new URL('../../target/', import.meta.url));
  const outputDir = join(target, 'ui-coverage');
  // Both drawing studies exercise static SVGs. The badges measure the runtime UIs.
  const cases = JSON.parse(readFileSync(join(target, 'browser.json'), 'utf8'))
    .filter(id => !id.startsWith('maryport-study.spec.mjs | '));
  const report = createReport(outputDir);
  const lines = await mergeCoverage(report, cases, results(join(target, 'gui-checks')));
  const summary = { commit: process.env.GITHUB_SHA, cases, sources: sourceNames, lines };
  writeFileSync(join(outputDir, 'summary.json'), JSON.stringify(summary, null, 2) + '\n');
  console.log('Measured ' + cases.length + ' UI cases across ' + sourceNames.length + ' sources', lines);
  for (const [key, count] of Object.entries(lines)) {
    appendFileSync(process.env.GITHUB_OUTPUT, key + '=' + JSON.stringify(count) + '\n');
  }
}
