import { readFile } from 'node:fs/promises';
import { pathToFileURL } from 'node:url';
import { expect, test, visit } from './coverage-fixture.mjs';
import { displayPath } from './support.mjs';

// Use the packaged viewer unchanged. Only the embedded recording in the
// response is replaced, leaving the accepted scenarios and packer untouched.
async function openArchive(page, transform, path = 'replay.html') {
  const html = await readFile(displayPath, 'utf8');
  const start = '<script id="simulation-data" type="application/json">';
  const from = html.indexOf(start) + start.length;
  const to = html.indexOf('</script>', from);
  const data = transform(JSON.parse(html.slice(from, to)));
  const payload = JSON.stringify(data).replaceAll('<', '\\u003c');
  const url = 'https://archive.invalid/' + path;
  await page.route(url, route => route.fulfill({
    contentType: 'text/html; charset=utf-8',
    body: html.slice(0, from) + payload + html.slice(to),
  }), { times: 1 });
  await visit(page, url);
}

const train = (page, name) => page.locator('#trains > li').filter({
  has: page.getByText(name, { exact: true }),
});

test.beforeEach(async ({ page }) => {
  await page.emulateMedia({ reducedMotion: 'reduce' });
});

test('B09 narrow replay shows waiting causes, train clearance and onward arrivals', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await visit(page, pathToFileURL(displayPath).href);
  // Observe the actual canvas labels alongside the accessible list. Secondary
  // labels suppressed at phone width must remain available in the summary.
  await page.locator('#diagram').evaluate(canvas => {
    const ctx = canvas.getContext('2d');
    const { fillText, clearRect } = ctx;
    ctx.clearRect = function (...args) {
      window.labels = [];
      return clearRect.apply(this, args);
    };
    ctx.fillText = function (text, ...args) {
      window.labels.push(text);
      return fillText.call(this, text, ...args);
    };
  });
  await page.locator('#scenario').selectOption({ label: 'Eight-train timetable' });
  const summary = page.locator('#block-summary');
  const scrub = page.locator('#scrub');
  const labels = await page.evaluate(() => window.labels);
  expect(labels).toEqual(expect.arrayContaining(['Ridge Main', 'Vale Main', 'Heath Main', 'Brook Main']));
  expect(labels).not.toContain('Ridge In B');
  await expect(summary).toContainText('Ridge In B: Train B');
  await expect(page.locator('#source')).toHaveText('B09');
  await expect(page.locator('#diagram-detail')).toBeHidden();
  await scrub.press('ArrowRight');
  await expect(scrub).toHaveValue('1');
  // Timings and train pairs from the independent B09 CLI regression.
  await expect(page.locator('#trains [data-waiting] .train-name')).toHaveText(
    ['Train B', 'Train D', 'Train F', 'Train H']);
  const waitingB = train(page, 'Train B').locator('.train-speed');
  await expect(waitingB).toHaveText('Waiting');
  await expect(waitingB).toHaveAttribute('title', 'route conflict');
  await expect(page.locator('#locks strong')).toHaveText(['Train A', 'Train C', 'Train E', 'Train G']);
  await scrub.press('ArrowRight');
  await expect(train(page, 'Train A').locator('.train-speed')).toHaveText(/^[1-9]\d* mm\/tick$/);
  await scrub.press('ArrowRight');
  await scrub.press('ArrowRight');
  await expect(summary).toContainText('Ridge Main: Train A, locked by Train A');
  // At tick four the head reaches Ridge Out A with the tail still on
  // Ridge Main (tests/b09_cli.rs). The viewer lists the occupancy keys.
  await expect(train(page, 'Train A').locator('.train-location')).toHaveText('Ridge Out A / Ridge Main');
  await scrub.press('ArrowRight');
  await scrub.press('ArrowRight');
  await expect(summary).toContainText('Ridge Main: clear, locked by Train B');
  await expect(waitingB).not.toHaveText('Waiting');
  await expect(train(page, 'Train C').locator('.train-speed')).toHaveAttribute('title', 'block occupied');
  await expect(page.locator('#arrivals')).toHaveText('2 / 12 services arrived');
  await scrub.press('End');
  await expect(page.locator('#arrivals')).toHaveText('12 / 12 services arrived');
  await expect(page.locator('#locks li')).toHaveCount(0);
  await expect(page.locator('#trains .train-location')).toHaveText([
    'Vale In B', 'Ridge Out B', 'Heath In B', 'Vale Out B',
    'Brook In B', 'Heath Out B', 'Ridge In B', 'Brook Out B',
  ]);
  await page.setViewportSize({ width: 1920, height: 1080 });
  await expect.poll(() => page.evaluate(() => window.labels)).toContain('Ridge In B');
  await expect(page.locator('#arrivals')).toHaveText('12 / 12 services arrived');
});

test('B06 replay retains crossover protection through a missing train reading', async ({ page }) => {
  const errors = [];
  page.on('pageerror', error => errors.push(error.message));
  await openArchive(page, ({ scenarios }) => {
    const crossing = scenarios.find(item => item.id === 'B06');
    // Compact archive with IDs instead of friendly captions and owner-only locks.
    delete crossing.source;
    delete crossing.description;
    for (const track of crossing.blocks) {
      delete track.label;
      delete track.labelAt;
    }
    for (const loco of crossing.trains) delete loco.label;
    for (const frame of crossing.frames) {
      for (const state of [...Object.values(frame.blocks), ...Object.values(frame.points)]) {
        if (state.lock) state.lock = state.lock.locomotive;
      }
      for (const loco of Object.values(frame.trains)) delete loco.occupied;
    }
    // Between known readings, one train record and one detector sample are lost.
    const gap = crossing.frames[7];
    delete gap.trains.B;
    gap.blocks['upper-west'].unknown = true;
    gap.detector = { block: 'upper-west', status: 'unknown' };
    return { scenarios: [crossing] };
  });
  const scrub = page.locator('#scrub');
  const position = train(page, 'B').locator('.train-location');
  const locks = page.locator('#locks');
  await expect(page.locator('#scenario-title')).toHaveText('Double-track crossover');
  await expect(position).toHaveText('upper-middle');
  for (let tick = 1; tick <= 7; tick++) await scrub.press('ArrowRight');
  await expect(position).toHaveText('Position unavailable');
  await expect(page.locator('#detector-headline')).toHaveText('upper-west · Unknown');
  await expect(page.locator('#block-summary')).toContainText('upper-west: Unknown, locked by A');
  await expect(locks.locator('strong')).toHaveText(['A']);
  await expect(locks).toContainText('west-diagonal');
  await scrub.press('ArrowRight');
  await expect(position).toHaveText('upper-middle');
  await expect(page.locator('#detector-status')).toBeHidden();
  await expect(page.locator('#block-summary')).toContainText('upper-west: clear, locked by A');
  await expect(train(page, 'B').locator('.train-speed')).toHaveAttribute('title', 'route conflict');
  await scrub.press('ArrowRight');
  await expect(locks.locator('strong')).toHaveText(['B']);
  await expect(locks).not.toContainText('west-diagonal');
  await scrub.press('End');
  await expect(position).toHaveText('upper-west');
  await expect(page.locator('#arrivals')).toHaveText('2 / 2 services arrived');
  expect(errors).toEqual([]);
});

test('incomplete replay packages show an error instead of an empty railway', async ({ page }) => {
  const errors = [];
  page.on('pageerror', error => errors.push(error.message));
  for (const archive of [
    () => ({}),
    () => ({ scenarios: [] }),
    ({ scenarios }) => ({ scenarios: [scenarios[0], { ...scenarios[1], frames: [] }] }),
  ]) {
    await openArchive(page, archive);
    await expect(page.locator('#surface')).toBeHidden();
    await expect(page.getByRole('alert')).toHaveText('Replay data could not be loaded. Open the packaged simulation display.');
    await expect(page.locator('#play')).toBeHidden();
  }
  for (const path of ['cab', 'tv']) {
    await openArchive(page, bundle => {
      delete bundle.liveMaryport.R13.routes;
      return bundle;
    }, path);
    await expect(page.locator('#load-error')).toHaveText('Live Maryport geometry could not be loaded.');
    await expect(page.locator('#live-start')).toBeHidden();
    await expect(page.locator('#diagram')).toBeHidden();
  }
  await visit(page, pathToFileURL(displayPath).href);
  await expect(page.locator('#load-error')).toBeHidden();
  await expect(page.locator('#play')).toBeVisible();
  expect(errors).toEqual([]);
});

test('seasonal replay shows daylight without borrowing a year from another frame', async ({ page }) => {
  await openArchive(page, ({ scenarios }) => {
    const railway = scenarios.find(item => item.id === 'R13');
    // Compare the dated weather format against a seasonal recording using
    // the reference summer and winter daylight times from docs/effects.md.
    railway.frames[0].layoutEffects = {
      operating_date: '2026-06-21', utc_offset_minutes: 60, daylight_offset_minutes: 60,
      minute_of_day: 990, lighting: 'day', weather: 'clear', cues: [],
      daylight: { season: 'summer', first_light: 219, sunrise: 277, sunset: 1315, last_light: 1372 },
    };
    railway.frames[1].layoutEffects = {
      minute_of_day: 990, lighting: 'dusk', weather: 'rain', cues: [],
      daylight: { season: 'winter', first_light: 470, sunrise: 515, sunset: 949, last_light: 994 },
    };
    return { scenarios: [railway] };
  });
  const date = page.locator('#season-date');
  const year = page.locator('#layout-year');
  const scrub = page.locator('#scrub');
  await expect(date).toHaveAttribute('datetime', '2026-06-21');
  await expect(year).toHaveText('2026');
  await expect(page.locator('#sunset')).toHaveText('21:55');
  await scrub.press('ArrowRight');
  await expect(date).toHaveText('21 Dec · GMT');
  await expect(date).not.toHaveAttribute('datetime');
  await expect(year).toBeEmpty();
  await expect(page.locator('#sunset')).toHaveText('15:49');
  await expect(page.locator('#layout-conditions')).toHaveText('Dusk · Rain');
  await expect(page.locator('#layout-map')).toHaveAttribute('data-layout-weather', 'rain');
  await scrub.press('ArrowRight');
  await expect(page.locator('#layout-environment')).toBeHidden();
  await expect(page.locator('#layout-map')).not.toHaveAttribute('data-layout-weather');
  await scrub.press('Home');
  await expect(date).toHaveText('21 Jun · BST');
  await expect(year).toHaveText('2026');
});
