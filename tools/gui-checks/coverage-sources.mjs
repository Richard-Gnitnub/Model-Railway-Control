// Match by the actual inline source. Cab, TV, replay and phone URLs vary, and
// a single URL can supply two different scripts and a stylesheet.
import { readFileSync } from 'node:fs';

function read(name) {
  return readFileSync(new URL(`../tv-display/${name}`, import.meta.url), 'utf8').replaceAll('\r\n', '\n');
}

const scripts = new Map();
const styles = new Map();
for (const name of ['monitor', 'accessory']) {
  const html = read(`${name}.html`).replace('<script>/*__LAYOUT_AUDIO__*/</script>', '');
  // Exclude the application/json simulation payload.
  const js = [...html.matchAll(/<script>([\s\S]*?)<\/script>/g)];
  const css = [...html.matchAll(/<style>([\s\S]*?)<\/style>/g)];
  if (js.length !== 1 || css.length !== 1) throw new Error('Review the inline UI coverage sources');
  scripts.set(js[0][1], `${name}.js`);
  styles.set(css[0][1], `${name}.css`);
}
const audio = read('layout-audio.js');
const marks = ['/*__RADIO_CLIPS__*/ {}', '/*__RADIO_REPLIES__*/ {}'];
if (marks.some(mark => audio.split(mark).length !== 2) || audio.indexOf(marks[0]) > audio.indexOf(marks[1])) {
  throw new Error('Review the layout audio markers');
}
const [prefix, rest] = audio.split(marks[0]);
const [between, suffix] = rest.split(marks[1]);
export const sourceNames = Object.freeze([...scripts.values(), ...styles.values(), 'layout-audio.js']);

function validClips(clips) {
  return Array.isArray(clips) && clips.length > 0 &&
    clips.every(clip => typeof clip === 'string' && /^[A-Za-z0-9+/]+={0,2}$/.test(clip));
}

function audioOffsets(source) {
  if (!source.startsWith(prefix) || !source.endsWith(suffix)) return;
  // build-data.py substitutes exactly two JSON objects. Never retain the
  // generated voice clips or pass their values to Monocart or the CI log.
  const values = source.slice(prefix.length, -suffix.length).split(between);
  if (values.length !== 2) throw new Error('Unexpected audio declarations');
  const edits = values.map((literal, index) => {
    let data;
    try {
      data = JSON.parse(literal);
    } catch {
      throw new Error('Malformed audio data');
    }
    const valid = index === 0 ? validClips : delay => Number.isSafeInteger(delay) && delay > 0;
    if (!data || typeof data !== 'object' || Array.isArray(data) || !Object.values(data).every(valid)) {
      throw new Error('Invalid audio data');
    }
    const start = prefix.length + (index === 0 ? 0 : values[0].length + between.length);
    return { start, end: start + literal.length, delta: marks[index].length - literal.length };
  });
  // V8 offsets are UTF-16 code units, like String.length. Code after both
  // substitutions needs both deltas. Nothing executable lives inside either.
  return offset => {
    let mapped = offset;
    for (const { start, end, delta } of edits) {
      if (offset > start && offset < end) throw new Error('Unexpected executable range inside audio data');
      if (offset >= end) mapped += delta;
    }
    return mapped;
  };
}

function checkSpan(start, end, length) {
  if (!Number.isSafeInteger(start) || !Number.isSafeInteger(end) || start < 0 || end <= start || end > length) {
    throw new Error('Invalid UI coverage offsets');
  }
}

export function collectPage(js, css) {
  const entries = [];
  for (const { source, functions } of js) {
    if (typeof source !== 'string') continue;
    const name = scripts.get(source);
    const remap = name ? offset => offset : audioOffsets(source);
    if (!remap) continue;
    if (!functions?.length) throw new Error('Missing JavaScript coverage');
    entries.push({
      url: name ?? 'layout-audio.js',
      source: name ? source : audio,
      functions: functions.map(({ functionName, isBlockCoverage, ranges }) => {
        if (typeof functionName !== 'string' || typeof isBlockCoverage !== 'boolean' || !ranges?.length) {
          throw new Error('Invalid UI function coverage');
        }
        return {
          functionName, isBlockCoverage,
          ranges: ranges.map(({ startOffset, endOffset, count }) => {
            checkSpan(startOffset, endOffset, source.length);
            if (!Number.isSafeInteger(count) || count < 0) throw new Error('Invalid UI hit count');
            return { startOffset: remap(startOffset), endOffset: remap(endOffset), count };
          }),
        };
      }),
    });
  }
  for (const { text, ranges } of css) {
    const name = styles.get(text);
    if (!name) continue;
    entries.push({
      url: name, text,
      ranges: ranges.map(({ start, end }) => {
        checkSpan(start, end, text.length);
        return { start, end };
      }),
    });
  }
  return entries;
}
