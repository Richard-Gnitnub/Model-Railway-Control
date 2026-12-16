import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { collectPage, sourceNames } from './coverage-sources.mjs';

const read = file => readFileSync(new URL(`../tv-display/${file}`, import.meta.url), 'utf8');
const privateURL = 'http://127.0.0.1:9999/cab?pairing=example';
const audio = read('layout-audio.js');
const packed = (clips, replies) => audio.replace('/*__RADIO_CLIPS__*/ {}', clips)
  .replace('/*__RADIO_REPLIES__*/ {}', replies);

function script(source, startOffset = 0, endOffset = source.length) {
  return {
    source, url: privateURL, sourceMap: privateURL, scriptId: '41',
    functions: [{ functionName: '', isBlockCoverage: true, ranges: [{ startOffset, endOffset, count: 1 }] }],
  };
}

test('canonical names merge the same inline code across TV, phone and replay', () => {
  assert.deepEqual([...sourceNames].sort(),
    ['accessory.css', 'accessory.js', 'layout-audio.js', 'monitor.css', 'monitor.js']);
  for (const name of ['monitor', 'accessory']) {
    const html = read(`${name}.html`);
    const body = html.split('<script>').at(-1).split('</script>')[0];
    const style = html.split('<style>')[1].split('</style>')[0];
    for (const url of [privateURL, 'http://localhost:1234/tv', 'file:///temporary/index.html']) {
      const result = collectPage([{ ...script(body), url }], [{ text: style, url, ranges: [] }]);
      assert.deepEqual(result.map(entry => entry.url), [`${name}.js`, `${name}.css`]);
      assert.deepEqual(result[1].ranges, []);
      assert.ok(!JSON.stringify(result).includes(url));
      assert.ok(!JSON.stringify(result).includes(privateURL));
    }
    assert.deepEqual(collectPage([script(body + 'extra();')], [{ text: style + 'a{}', ranges: [] }]), []);
  }
  assert.deepEqual(collectPage([{ url: privateURL }, script('{"simulator":42}')], []), []);
});

test('different voice builds retain identical source and function boundaries without payloads', () => {
  const marker = 'function noiseGenerator()';
  for (const source of [packed('{}', '{}'), packed('{"brake_test":["QUJDRA==","YWJj"]}', '{"brake_test": 1800}')]) {
    const entry = script(source);
    const start = source.indexOf(marker);
    entry.functions.push(...script(source, start, start + marker.length).functions);
    const [result] = collectPage([entry], []);
    assert.equal(result.url, 'layout-audio.js');
    assert.ok(result.source === audio);
    const [outer, inner] = result.functions.map(fn => fn.ranges[0]);
    assert.deepEqual(outer, { startOffset: 0, endOffset: audio.length, count: 1 });
    assert.equal(inner.startOffset, audio.indexOf(marker));
    assert.equal(audio.slice(inner.startOffset, inner.endOffset), marker);
    assert.ok(!JSON.stringify(result).includes('QUJDRA=='));
  }
});

test('reject corrupted data and impossible offsets without echoing the input', () => {
  const source = packed('{"wagon_set_out":["YWJj"]}', '{}');
  const payload = source.indexOf('YWJj');
  assert.throws(() => collectPage([script(packed('private text', '{}'))], []), /^Error: Malformed audio data$/);
  assert.throws(() => collectPage([script(packed('{}', '{"delay": -1}'))], []), /Invalid audio data/);
  assert.throws(() => collectPage([script(source, payload)], []), /inside audio data/);
  assert.throws(() => collectPage([script(source, 0, source.length + 1)], []), /offsets/);
  const text = read('monitor.html').split('<style>')[1].split('</style>')[0];
  assert.throws(() => collectPage([], [{ text, ranges: [{ start: -1, end: 1 }] }]), /offsets/);
});
