import { fileURLToPath, pathToFileURL } from 'node:url';
import { expect, test, visit } from './coverage-fixture.mjs';
import { displayPath, launchMaryport } from './support.mjs';

test.use({ viewport: { width: 1600, height: 900 } });

// Keep only the simulator viewport. Never capture a pairing dialogue or URL.
async function capture(page, name) {
  await expect(page.locator('#operator-qr')).toBeHidden();
  await expect(page.locator('#operator-pair-link')).toBeHidden();
  const path = fileURLToPath(new URL(`../../target/displays/${name}.png`, import.meta.url));
  await page.screenshot({ path });
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true);
}

async function checkNorth(page) {
  const north = page.locator('#diagram-north');
  await expect(north).toBeVisible();
  await expect(north).toContainText('North');
  await expect(north).toHaveAttribute('aria-label', 'North to the right');
  await expect(north.locator('path')).toHaveAttribute('d', 'M3 12h18m-7-7 7 7-7 7');
}

// Check the plan independently of the view's compass label. T1 is at Workington,
// T2 at Carlisle. The platform is west of both mains and the yard is inside them.
function matchesMaryport(paths) {
  const platform = paths['down-platform'];
  const down = paths['down-west'];
  const up = paths['up-west'];
  const siding = paths['goods-siding'];
  const yard = paths.headshunt;
  const top = path => Math.min(...path.map(([, y]) => y));
  return down[0][0] < down.at(-1)[0]
    && top(platform) < top(down) && top(down) < top(up) && top(up) < top(siding)
    && siding[0][0] > yard[0][0] && yard.at(-1)[1] > yard[0][1]
    && ['up-ne-liftout', 'down-ne-liftout'].every(id => paths[id].every(([x, y]) =>
      x > down.at(-1)[0] && y > top(siding)));
}

function smoothBend(path, maxCosine = .9) {
  if (path.length < 3) return false;
  if (path.some(([x, y], i) => i && path[i - 1][0] === x && path[i - 1][1] === y)) return false;
  const angles = path.slice(1).map(([x, y], i) => Math.atan2(y - path[i][1], x - path[i][0]));
  const cosine = (a, b) => Math.cos(a - b);
  return cosine(angles[0], angles.at(-1)) < maxCosine
    && angles.slice(1).every((angle, i) => cosine(angle, angles[i]) > .96);
}

// Clockwise R13 plan. Follow the Up east approach into the deeper siding.
// The headshunt continues from the siding after a reversal at the yard toe.
function followsR13(paths) {
  const lead = paths['xo3-lead'];
  const siding = paths['goods-siding'];
  if (!lead?.length || !siding?.length || !paths.headshunt?.length) return false;
  const angles = lead.slice(1).map(([x, y], i) => Math.atan2(y - lead[i][1], x - lead[i][0]));
  const tangent = (a, b) => {
    const [x, y] = a.at(-1);
    const [u, v] = a.at(-2);
    const [p, q] = b[1];
    return x === b[0][0] && y === b[0][1]
      && Math.cos(Math.atan2(y - v, x - u) - Math.atan2(q - y, p - x)) > .995;
  };
  return lead[0][0] < lead.at(-1)[0] && lead[0][1] > lead.at(-1)[1]
    // The R13 lead turns about 25 degrees. The yard roads turn further.
    && smoothBend(lead, .95) && smoothBend(siding) && smoothBend(paths.headshunt)
    && angles.every((angle, i) => angle >= -Math.PI / 2 && angle < 0 && (!i || angle >= angles[i - 1]))
    && tangent(paths['up-east'], lead)
    && tangent(lead, [...siding].reverse())
    && tangent(siding, paths.headshunt);
}

// Independent R13 plan datums (8e3cad0d317b), in [north, east] millimetres.
// Each row gives the two ends in running order and a point on the intervening curve.
// A trace may simplify chords without keeping the same sample indices.
const r13Datums = {
  'down-west': [[560.08, 388.87], [2779.92, 388.87], [1670, 222.50]],
  'up-west': [[235, 1092.20], [3105, 1092.20], [1667.50, 277.50]],
  'down-platform': [[1046.29, 202.28], [2293.71, 202.28], [1666.86, 167.50]],
  'down-ne-liftout': [[3157.50, 1600], [2922.68, 2416.86], [3103.88, 2149.73]],
  'up-ne-liftout': [[3105, 1600], [2878.65, 2370.57], [3054.09, 2110.60]],
  'down-east': [[2922.68, 2416.86], [523.68, 412.36], [2367.15, 2622.50]],
  'up-east': [[2878.65, 2370.57], [235, 1436], [2339.64, 2570]],
  'xo1-lead': [[523.68, 412.36], [235, 1092.20], [286.26, 730.45]],
  'xo2-lead': [[2816.32, 412.36], [3105, 1092.20], [3053.74, 730.45]],
  'xo3-lead': [[235, 1436], [357.74, 896], [260.51, 1165.84]],
  'goods-siding': [[2440, 452.89], [357.74, 896], [645.02, 542.07]],
  headshunt: [[357.74, 896], [331.96, 2004.97], [285, 1730.98]],
};

function distanceToTrace(path, [x, y]) {
  return Math.min(...path.slice(1).map(([bx, by], i) => {
    const [ax, ay] = path[i];
    const dx = bx - ax, dy = by - ay;
    const t = Math.max(0, Math.min(1, ((x - ax) * dx + (y - ay) * dy) / (dx * dx + dy * dy)));
    return Math.hypot(x - ax - dx * t, y - ay - dy * t);
  }));
}

test('R13 curves off Up east into the siding and reverses to reach the headshunt', async ({ page }) => {
  await page.emulateMedia({ reducedMotion: 'reduce' });
  await visit(page, pathToFileURL(displayPath).href);
  await expect(page.locator('#scenario-title')).toHaveText('Maryport R13');
  await checkNorth(page);
  const { paths, previous, routes, crossing } = await page.locator('#simulation-data').evaluate(element => {
    const { scenarios, liveMaryport } = JSON.parse(element.textContent);
    const blocks = plan => Object.fromEntries(plan.blocks.map(block => [block.id, block.path]));
    const plan = scenarios.find(s => s.id === 'R13');
    return {
      paths: blocks(plan), previous: blocks(scenarios.find(s => s.id === 'B11')),
      routes: liveMaryport.R13.routes,
      crossing: plan.frames.findIndex(({ trains }) => trains.shunter.block === 'xo3-lead'
        && trains.shunter.occupied.length === 1),
    };
  });
  expect(matchesMaryport(paths)).toBe(true);
  expect(Object.keys(paths)).toHaveLength(19);
  for (const [id, [a, b, datum]] of Object.entries(r13Datums)) {
    const path = paths[id];
    expect([path[0], path.at(-1)], id).toEqual([a, b]);
    expect(distanceToTrace(path, datum), id).toBeLessThan(.20);
    expect(distanceToTrace([a, b], datum), id).toBeGreaterThan(.20);
  }
  const berth = paths['down-platform'];
  const length = berth.slice(1).reduce((mm, [x, y], i) => mm + Math.hypot(x - berth[i][0], y - berth[i][1]), 0);
  expect(Math.round(length)).toBe(1250);
  expect(followsR13(paths)).toBe(true);
  expect(followsR13(previous)).toBe(false);
  const lead = paths['xo3-lead'];
  expect(followsR13({ ...paths, 'xo3-lead': undefined })).toBe(false);
  for (const shift of [6, 100]) {
    const kink = lead.map(([x, y], i) => i === Math.floor(lead.length / 2) ? [x + shift, y] : [x, y]);
    expect(followsR13({ ...paths, 'xo3-lead': kink })).toBe(false);
  }
  expect(followsR13({ ...paths, 'xo3-lead': [...lead].reverse() })).toBe(false);
  expect(routes['up-to-siding']).toEqual({
    blocks: ['up-east', 'xo3-lead', 'goods-siding'], directions: ['b', 'b', 'a'],
  });
  expect(routes['siding-to-headshunt']).toEqual({
    blocks: ['goods-siding', 'headshunt'], directions: ['b', 'b'],
  });
  for (const { blocks } of Object.values(routes)) {
    const i = blocks.indexOf('xo3-lead');
    if (i >= 0) expect([blocks[i - 1], blocks[i + 1]]).not.toContain('headshunt');
  }
  expect(crossing).toBeGreaterThan(0);
  await page.locator('#scrub').evaluate((slider, index) => {
    slider.value = String(index);
    slider.dispatchEvent(new Event('input'));
  }, crossing);
  await expect(page.locator('#block-summary')).toContainText('XO3 lead: Shunter');
  await capture(page, 'r13');
  await page.locator('#diagram-detail').click();
  await expect(page.locator('#diagram-detail')).toHaveAttribute('aria-pressed', 'true');
  await capture(page, 'r13-details');
});

test('R13 keeps both train names and equal scales from phone to Full HD', async ({ page }) => {
  await page.emulateMedia({ reducedMotion: 'reduce' });
  for (const viewport of [
    { width: 1920, height: 1080 }, { width: 1600, height: 900 },
    { width: 1280, height: 720 }, { width: 412, height: 844 },
  ]) {
    await page.setViewportSize(viewport);
    await visit(page, pathToFileURL(displayPath).href);
    await expect(page.locator('#scenario-title')).toHaveText('Maryport R13');
    await checkNorth(page);
    // ResizeObserver sizes the backing store after the labels appear. A click
    // before that first resize changes the button but paints no track.
    await expect.poll(() => page.locator('#diagram').evaluate(canvas => {
      const { width, height } = canvas.getBoundingClientRect();
      return width > 1 && height > 1 && canvas.hasAttribute('width') && canvas.hasAttribute('height')
        && canvas.width === Math.round(width * devicePixelRatio)
        && canvas.height === Math.round(height * devicePixelRatio);
    })).toBe(true);
    // Observe one real redraw, including the canvas transform and CSS sizing.
    const { span, depth, captions } = await page.locator('#diagram').evaluate(canvas => {
      const ctx = canvas.getContext('2d');
      const rect = canvas.getBoundingClientRect();
      const paths = [];
      const captions = [];
      const fillText = ctx.fillText;
      ctx.fillText = function (text, ...args) {
        captions.push(text);
        fillText.call(this, text, ...args);
      };
      for (const method of ['moveTo', 'lineTo']) {
        const draw = ctx[method];
        ctx[method] = function (x, y) {
          if (method === 'moveTo') paths.push([]);
          const p = this.getTransform().transformPoint({ x, y });
          paths.at(-1).push([p.x * rect.width / canvas.width, p.y * rect.height / canvas.height]);
          draw.call(this, x, y);
        };
      }
      try {
        document.querySelector('#diagram-detail').click();
      } finally {
        delete ctx.fillText;
        delete ctx.moveTo;
        delete ctx.lineTo;
      }
      // Up west has the largest left-to-right span of any single stroke.
      if (!paths.length) throw new Error('Details did not redraw the R13 track');
      const across = path => path.at(-1)[0] - path[0][0];
      const up = paths.sort((a, b) => across(b) - across(a))[0];
      return { span: across(up), depth: up[0][1] - Math.min(...up.map(([, y]) => y)), captions };
    });
    // The platform train used to lose its name against the closely spaced tracks.
    expect(captions).toEqual(expect.arrayContaining(['Shunter', 'Passenger']));
    expect(span).toBeGreaterThan(150);
    // XO1 Up to XO2 Up spans 2870 mm. The bow reaches 814.70 mm west of the toes.
    expect(Math.abs(depth - span * 814.70 / 2870)).toBeLessThan(1);
    if (viewport.width === 1920) await capture(page, 'r13-details-1080p');
    if (viewport.width === 1280) await capture(page, 'r13-720p');
    if (viewport.width === 412) await capture(page, 'r13-narrow');
  }
});

test('R12 keeps the rotated platform, yard and two curved lift-out spans', async ({ page }) => {
  await visit(page, pathToFileURL(displayPath).href);
  const paths = await page.locator('#simulation-data').evaluate(element => {
    const plan = JSON.parse(element.textContent).scenarios.find(s => s.id === 'B11');
    return Object.fromEntries(plan.blocks.map(block => [block.id, block.path]));
  });
  expect(Object.keys(paths)).toHaveLength(19);
  expect(matchesMaryport(paths)).toBe(true);
  expect(matchesMaryport({ ...paths, 'down-west': [...paths['down-west']].reverse() })).toBe(false);
  for (const id of ['up-ne-liftout', 'down-ne-liftout', 'goods-siding', 'headshunt']) {
    const path = paths[id];
    expect(smoothBend(path), id).toBe(true);
    expect(smoothBend([path[0], ...path]), id).toBe(false);
    expect(smoothBend([path[0], path.at(-1)]), id).toBe(false);
  }
  expect(smoothBend([[0, 0], [0, 40], [40, 40]])).toBe(false);
});

test('offline Maryport and eight-train overviews fit the display', async ({ page }) => {
  await page.emulateMedia({ reducedMotion: 'reduce' });
  await visit(page, pathToFileURL(displayPath).href);
  await page.getByRole('combobox', { name: 'Scenario' }).selectOption({ label: 'Maryport R12' });
  await expect(page.locator('#scenario-title')).toHaveText('Maryport R12');
  await expect(page.locator('#diagram')).toBeInViewport();
  await page.getByRole('button', { name: 'Next frame' }).click();
  await checkNorth(page);
  const detail = page.locator('#diagram-detail');
  await expect(detail).toHaveAttribute('aria-pressed', 'false');
  await capture(page, 'b11');
  // Compare one paused frame. No clock, simulation or reference-image dependency.
  const canvas = page.locator('#diagram');
  const plain = await backdrop(page);
  const simple = await canvas.evaluate(element => element.toDataURL());
  const unchanged = () => canvas.evaluate((element, saved) => element.toDataURL() === saved, simple);
  await detail.click();
  await expect(detail).toHaveAttribute('aria-pressed', 'true');
  await expect.poll(unchanged).toBe(false);
  expect(await backdrop(page)).toEqual(plain);
  await capture(page, 'b11-details');
  await detail.click();
  await expect(detail).toHaveAttribute('aria-pressed', 'false');
  await expect.poll(unchanged).toBe(true);
  await page.getByRole('combobox', { name: 'Scenario' }).selectOption({ label: 'Eight-train timetable' });
  await expect(page.locator('#trains > li')).toHaveCount(8);
  await expect(page.locator('#diagram-north')).toBeHidden();
  await expect(detail).toBeHidden();
  await expect(page.locator('#diagram')).toBeInViewport();
  await capture(page, 'b09');
});

test('live pickup draws the shunter on the R13 crossover under lock', async ({ page: tv, context }) => {
  const live = await launchMaryport({ args: ['--wagon-pickup'], tickMs: 350 });
  try {
    // Freeze only the TV feed at an actual crossing, leaving the cab connected.
    let frame = await live.state();
    await tv.route('**/api/state', route => route.fulfill({ json: frame }));
    const cab = await context.newPage();
    await Promise.all([visit(tv, live.origin + '/tv'), visit(cab, live.origin + '/cab')]);
    await expect(tv).toHaveTitle('Maryport R13 · Live TV');
    await expect(cab).toHaveTitle('Maryport R13 · Browser cab');
    await checkNorth(tv);
    await cab.getByRole('button', { name: 'Start wagon pickup', exact: true }).click();
    await expect.poll(async () => {
      frame = await live.state();
      const train = frame.state.railway.locomotives.find(loco => loco.id === 'shunter');
      return train.active_route === 'up-to-siding' && train.block === 'xo3-lead'
        && frame.state.railway.occupancy['up-east'] === null;
    }, { intervals: [60], timeout: 15000 }).toBe(true);
    await expect(tv.locator('#tick')).toHaveText(String(frame.state.railway.tick));
    await expect(tv.locator('#block-summary')).toContainText('XO3 lead: Shunter, locked by Shunter');
    await tv.locator('#diagram-detail').click();
    await expect(tv.locator('#locks')).toContainText('XO3 Up');
    await capture(tv, 'r13-xo3');
    // A legacy route ID must never draw a direct path to the headshunt on R13.
    frame.state.railway.locomotives.find(loco => loco.id === 'shunter').active_route = 'shunt-to-headshunt';
    frame.revision++;
    await expect(tv.locator('#mode-status')).toHaveText('Connection lost');
    await expect(tv.locator('#scenario-title')).toHaveText('Maryport R13');
  } finally {
    await live.close();
  }
});

test('live views never substitute a replay while waiting for a connection', async ({ page }) => {
  const live = await launchMaryport();
  try {
    for (const view of ['tv', 'cab']) {
      await page.route('**/api/state', route => route.abort());
      await visit(page, live.origin + '/' + view);
      await expect(page.locator('#mode-status')).toHaveText('Connection lost');
      expect.soft(await page.locator('#diagram').isVisible(), view).toBe(false);
      expect.soft(await page.locator('#trains li').count(), view).toBe(0);
      await page.unroute('**/api/state');
      await expect(page.locator('#mode-status')).toHaveText('Live simulation');
      await expect(page.locator('#diagram')).toBeVisible();
      await expect(page.locator('#trains li')).toHaveCount(2);
    }
  } finally {
    await live.close();
  }
});

async function backdrop(page) {
  return page.locator('#layout-map').evaluate(map => {
    const { x, y, width, height } = map.getBoundingClientRect();
    const layers = [map, map.querySelector('#diagram')].flatMap(element =>
      [null, '::before', '::after'].map(pseudo => {
        const style = getComputedStyle(element, pseudo);
        return [style.backgroundColor, style.backgroundImage, style.animationName];
      }));
    return { x, y, width, height, layers };
  });
}

test('lighting and weather update on TV without moving or recolouring the map', async ({ page: tv, context }) => {
  const live = await launchMaryport({ args: ['--layout-effects'], tickMs: 300 });
  try {
    const cab = await context.newPage();
    await Promise.all([visit(tv, live.origin + '/tv'), visit(cab, live.origin + '/cab')]);
    const conditions = tv.locator('#layout-conditions');
    const clock = tv.locator('#layout-clock');
    await expect(clock).toBeVisible();
    await expect(clock).toHaveText('16:30');
    await expect(conditions).toBeVisible();
    await expect(conditions).toHaveText('Day · Clear');
    const start = await backdrop(tv);
    await cab.locator('#live-start').click();
    await expect(clock).not.toHaveText('16:30');
    await capture(tv, 'tv-clear');
    await capture(cab, 'cab');
    await cab.locator('#layout-weather').selectOption('rain');
    await expect(conditions).toHaveText(/^(Dusk|Night) · Rain$/, { timeout: 12000 });
    const rain = await backdrop(tv);
    await capture(tv, 'tv-rain');
    await cab.locator('#layout-weather').selectOption('fog');
    await expect(conditions).toHaveText(/ · Fog$/);
    const fog = await backdrop(tv);
    await capture(tv, 'tv-fog');
    for (const frame of [start, rain, fog]) {
      expect.soft(frame.layers.every(([, , animation]) => animation === 'none')).toBe(true);
      expect.soft(frame).toEqual(start);
    }
  } finally {
    await live.close();
  }
});

test('one seasonal daylight profile and weather report serve cab and TV', async ({ page: tv, context }) => {
  const live = await launchMaryport({ args: ['--layout-effects'] });
  try {
    const cab = await context.newPage();
    await Promise.all([visit(tv, live.origin + '/tv'), visit(cab, live.origin + '/cab')]);
    await expect(tv.locator('#layout-weather-field')).toBeHidden();
    await expect(cab.locator('#layout-season')).toHaveValue('spring');
    await expect(tv.locator('#layout-clock')).toHaveText('16:30');
    const start = await backdrop(tv);
    await cab.locator('#layout-weather').selectOption('rain');
    for (const [season, date, phase, times] of [
      ['Spring', '21 Mar · GMT', 'Day', ['05:38', '06:14', '18:29', '19:05']],
      ['Summer', '21 Jun · BST', 'Day', ['03:39', '04:37', '21:55', '22:52']],
      ['Autumn', '21 Sep · BST', 'Day', ['06:21', '06:58', '19:15', '19:51']],
      ['Winter', '21 Dec · GMT', 'Dusk', ['07:50', '08:35', '15:49', '16:34']],
    ]) {
      await cab.locator('#layout-season').selectOption(season.toLowerCase());
      for (const display of [tv, cab]) {
        await expect(display.getByRole('heading', { name: 'Maryport weather' })).toBeVisible();
        await expect(display.locator('#season-name')).toHaveText(season);
        await expect(display.locator('#season-date')).toHaveText(date);
        await expect(display.locator('#layout-conditions')).toHaveText(phase + ' · Rain');
        await expect(display.locator('#daylight time')).toHaveText(times);
      }
      expect(await backdrop(tv)).toEqual(start);
    }
    await capture(tv, 'winter');
    const passenger = tv.locator('#trains .train-name').filter({ hasText: 'Passenger' });
    await expect(passenger).toBeVisible();
    expect(await passenger.evaluate(name => {
      const text = document.createRange();
      text.selectNodeContents(name);
      return text.getClientRects().length;
    })).toBe(1);
    await tv.setViewportSize({ width: 918, height: 720 });
    const board = tv.getByRole('region', { name: 'Cab readings and timetable' });
    const lastMovement = board.locator('tbody tr').last();
    await board.scrollIntoViewIfNeeded();
    await board.focus();
    await board.press('End');
    await expect(lastMovement).toBeInViewport({ ratio: 0.95 });
    await board.press('Home');
    await expect(board.locator('tbody tr').first()).toBeInViewport();
    await tv.evaluate(() => window.scrollTo(0, 0));
    await capture(tv, 'compact-tv');
    await cab.setViewportSize({ width: 390, height: 844 });
    await expect(cab.locator('#layout-season')).toBeVisible();
    await expect(cab.locator('#layout-date')).toBeVisible();
    await capture(cab, 'winter-phone');
    await cab.locator('#layout-weather').selectOption('clear');
    await expect(tv.locator('#layout-conditions')).toHaveText('Dusk · Clear');
    await expect(tv.locator('#scene-icon .horizon')).toBeVisible();
  } finally {
    await live.close();
  }
});

test('a cab date survives polling and advances on both screens across midnight and BST', async ({ page: tv, context }) => {
  const live = await launchMaryport({ args: ['--layout-effects'], tickMs: 150 });
  try {
    const cab = await context.newPage();
    await tv.setViewportSize({ width: 1920, height: 1080 });
    await Promise.all([visit(tv, live.origin + '/tv'), visit(cab, live.origin + '/cab')]);
    await checkNorth(tv);
    await expect(tv.locator('#layout-date')).toBeHidden();
    const input = cab.locator('#layout-date');
    await expect(input).toHaveAttribute('type', 'date');
    await expect(input).toHaveValue('2026-03-21');
    await expect(tv.locator('#sunrise')).toHaveText('06:14');
    const start = await backdrop(tv);
    await capture(tv, 'tv-1080');

    // Change the date without changing season, time or weather.
    await input.fill('2026-03-28');
    await input.blur();
    for (const display of [tv, cab]) {
      await expect(display.locator('#season-date')).toHaveAttribute('datetime', '2026-03-28');
      await expect(display.locator('#season-date')).toHaveText('28 Mar · GMT');
      await expect(display.locator('#season-name')).toHaveText('Spring');
      await expect(display.locator('#layout-clock')).toHaveText('16:30');
      await expect(display.locator('#sunrise')).not.toHaveText('06:14');
    }
    await expect(tv.locator('#daylight time')).toHaveText(await cab.locator('#daylight time').allTextContents());
    expect(await backdrop(tv)).toEqual(start);
    await capture(tv, 'tv-date');
    await capture(cab, 'cab-date');

    await cab.locator('#live-start').click();
    await expect(tv.locator('#layout-clock')).not.toHaveText('16:30');
    await expect(input).toHaveValue('2026-03-28');
    // A screen may miss individual ticks. Both must display the next BST morning.
    for (const display of [tv, cab]) {
      await expect(display.locator('#season-date')).toHaveText('29 Mar · BST', { timeout: 20000 });
      await expect(display.locator('#season-date')).toHaveAttribute('datetime', '2026-03-29');
      await expect(display.locator('#layout-clock')).toHaveText(/^(0[2-9]|1[0-2]):[0-5]0$/);
    }
    await expect(input).toHaveValue('2026-03-29');
    expect(await backdrop(tv)).toEqual(start);
    await capture(tv, 'tv-bst');
  } finally {
    await live.close();
  }
});

test('the Maryport detail switch preserves signal failures, emergency alerts and route locks', async ({ page: tv, context }) => {
  const live = await launchMaryport({ args: ['--signalled-timetable'], tickMs: 200 });
  try {
    const cab = await context.newPage();
    await Promise.all([visit(tv, live.origin + '/tv'), visit(cab, live.origin + '/cab')]);
    await cab.locator('#live-start-drill').click();
    const signal = tv.locator('[data-signal="up-lift-out"]');
    await expect(signal).toContainText('Proof lost', { timeout: 15000 });
    await cab.getByRole('button', { name: 'Emergency stop', exact: true }).click();
    const alert = tv.getByRole('alert').filter({ hasText: 'Emergency stop active' });
    await expect(alert).toContainText('Standstill verified');
    const detail = tv.locator('#diagram-detail');
    await expect(detail).toHaveAttribute('aria-pressed', 'false');
    for (const pressed of ['true', 'false']) {
      await detail.click();
      await expect(detail).toHaveAttribute('aria-pressed', pressed);
      await expect(alert).toBeVisible();
      await expect(signal).toHaveAttribute('data-aspect', 'red');
      await expect(signal).toContainText('Proof lost');
      await expect(tv.locator('#locks')).toContainText('Up lift-out');
    }
  } finally {
    await live.close();
  }
});

test('the Class 37 desk fits a phone viewport under cab control', async ({ page }) => {
  const live = await launchMaryport({ args: ['--locomotive-cab', 'class-37'] });
  try {
    await page.setViewportSize({ width: 390, height: 844 });
    await visit(page, live.origin + '/cab');
    await page.locator('#live-start').click();
    await page.locator('#live-acquire').click();
    await expect(page.locator('#desk-power')).toBeEnabled();
    await page.evaluate(() => window.scrollTo(0, 0));
    await expect(page.locator('#desk-service-stop')).toBeInViewport({ ratio: 1 });
    await capture(page, 'phone');
  } finally {
    await live.close();
  }
});
