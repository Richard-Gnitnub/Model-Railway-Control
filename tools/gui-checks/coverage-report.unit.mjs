import assert from 'node:assert/strict';
import { mkdtempSync, rmSync, statSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import { createReport, mergeCoverage, totals } from './coverage-report.mjs';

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

test('Monocart merges shared lines once and keeps a wholly unused stylesheet in the denominator', async t => {
  const directory = mkdtempSync(join(tmpdir(), 'maryport-'));
  t.after(() => rmSync(directory, { recursive: true, force: true }));
  const js = name => {
    const source = 'const ' + name + ' = 1;';
    return { url: name + '.js', source, functions: [{ functionName: '', isBlockCoverage: true,
      ranges: [{ startOffset: 0, endOffset: source.length, count: 1 }] }] };
  };
  const css = (name, used) => {
    const text = '.' + name + ' { color: green; }';
    return { url: name + '.css', text, ranges: used ? [{ start: 0, end: text.length }] : [] };
  };
  const monitor = () => [js('monitor'), { ...js('audio'), url: 'layout-audio.js' }, css('monitor', true)];
  const records = [
    { id: 'cab.spec.mjs | cab', entries: monitor() },
    { id: 'tv.spec.mjs | TV', entries: monitor() },
    { id: 'accessory.spec.mjs | drill', entries: [js('accessory'), css('accessory', false)] },
  ];
  const counts = await mergeCoverage(createReport(directory), records.map(r => r.id), records);
  assert.deepEqual(counts, { javascript: { covered: 3, total: 3 }, css: { covered: 1, total: 2 } });
  assert.ok(statSync(join(directory, 'index.html')).size > 0);
});
