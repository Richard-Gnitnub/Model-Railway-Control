import assert from 'node:assert/strict';
import { test } from 'node:test';
import { mergeCoverage, totals } from './coverage-report.mjs';

const file = (sourcePath, covered, total) => ({ sourcePath, summary: { lines: { covered, total } } });
const files = [
  file('monitor.js', 12, 20), file('layout-audio.js', 0, 3), file('accessory.js', 9, 10),
  file('monitor.css', 25, 26), file('accessory.css', 4, 4),
];

test('Line counts are weighted by source size and remain separate across languages', () => {
  assert.deepEqual(totals(files), {
    javascript: { covered: 21, total: 33 }, css: { covered: 29, total: 30 },
  });
  assert.throws(() => totals(files.slice(1)), /Missing UI sources/);
  assert.throws(() => totals([...files, files[0]]), /duplicate/);
  assert.throws(() => totals([file('monitor.js', 9, 8)]), /Invalid/);
});

test('Missing tests, repeated evidence and lost CSS cannot qualify an otherwise complete report', async () => {
  const report = { add: async () => {}, generate: async () => ({ files }) };
  const ids = ['cab.spec.mjs | A', 'accessory.spec.mjs | B'];
  const cab = { id: ids[0], entries: ['monitor.js', 'monitor.css', 'layout-audio.js'].map(url => ({ url })) };
  const gear = { id: ids[1], entries: [{ url: 'accessory.js' }, { url: 'accessory.css' }] };
  assert.deepEqual(await mergeCoverage(report, ids, [gear, cab]), totals(files));
  await assert.rejects(mergeCoverage(report, ids, [cab]), /Missing UI tests/);
  await assert.rejects(mergeCoverage(report, ids, [cab, cab]), /duplicate/);
  await assert.rejects(mergeCoverage(report, ids, [cab, { ...gear, entries: gear.entries.slice(0, 1) }]), /Incomplete/);
  const extra = { ...gear, entries: [...gear.entries, { url: 'https://example.org/?invite=private' }] };
  await assert.rejects(mergeCoverage(report, ids, [cab, extra]), /unrecognised/);
});
