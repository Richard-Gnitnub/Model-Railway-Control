import { writeFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import { expect, test, visit } from './coverage-fixture.mjs';
import { launchMaryport } from './support.mjs';

const settings = { args: ['--r13-automatic'], tickMs: 100 };
const hd = { width: 1920, height: 1080 };
const uhd = { width: 3840, height: 2160 };
const output = name => fileURLToPath(new URL(`../../target/displays/r13-automatic-${name}`, import.meta.url));
const calls = page => page.locator('#passenger-calls tr');
const call = (page, id) => page.locator(`#passenger-calls tr[data-movement="${id}"]`);
const timeAt = tick => new Date(Date.UTC(2026, 2, 21, 16, 30, 3 * tick)).toISOString().slice(11, 19);

test.use({ viewport: hd });

async function connect(cab, tv, server) {
  await Promise.all([visit(cab, server.origin + '/cab'), visit(tv, server.origin + '/tv')]);
  for (const page of [cab, tv]) {
    await expect(page.locator('#service-progress')).toHaveText('Ready to start');
    await expect(page.locator('#layout-clock')).toHaveText('16:30:00');
    await expect(page.locator('#daylight time')).toHaveCount(4);
    await expect(calls(page)).toHaveCount(5);
    await expect(page.locator('#freight-moves tr')).toHaveCount(4);
    await expect(page.locator('#surface')).toHaveAttribute('data-automatic', '');
    await expect(page.locator('#surface :is(select,input,a):visible')).toHaveCount(0);
    await expect(page.locator('#train-panel, #live-owner, #activity, #manual-goods').filter({ visible: true })).toHaveCount(0);
  }
  await expect(cab.locator('button:visible')).toHaveText('Start Automation');
  await expect(cab.locator('#layout-map')).toBeHidden();
  await expect(tv.locator('button:visible:not(#signal-targets button)')).toHaveCount(0);
  await expect(tv.locator('#signal-targets button')).toHaveCount(12);
}

async function press(cab, id, action) {
  const [response] = await Promise.all([
    cab.waitForResponse(r => r.url().endsWith('/api/cab') && r.request().postDataJSON()?.action === action),
    cab.locator(id).click(),
  ]);
  expect(response.status()).toBe(200);
  const { outcome, snapshot } = await response.json();
  expect(outcome).toBe('applied');
  return snapshot;
}

async function checkScreen(tv) {
  await expect.poll(() => tv.locator('#diagram').evaluate(canvas => {
    const rect = canvas.getBoundingClientRect();
    return rect.height > innerHeight * .52 && rect.width > innerWidth * .95
      && canvas.width === Math.round(rect.width * devicePixelRatio)
      && canvas.height === Math.round(rect.height * devicePixelRatio);
  })).toBe(true);
  const { met, map, board, width, height, font } = await tv.evaluate(() => {
    const bounds = id => document.getElementById(id).getBoundingClientRect().toJSON();
    return { met: bounds('layout-environment'), map: bounds('layout-map'), board: bounds('service-board'),
      width: innerWidth, height: innerHeight, font: parseFloat(getComputedStyle(document.querySelector('#passenger-calls th')).fontSize) };
  });
  expect(met.bottom).toBeLessThanOrEqual(map.top);
  expect(map.bottom).toBeLessThanOrEqual(board.top);
  expect(board.bottom).toBeLessThanOrEqual(height);
  expect(map.width).toBeGreaterThan(width * .95);
  expect(font).toBeGreaterThanOrEqual(width / 120);
}

async function capture(cab, tv, stage) {
  for (const [name, size] of [['1080p', hd], ['4k', uhd]]) {
    await Promise.all([cab.setViewportSize(size), tv.setViewportSize(size)]);
    if (stage !== 'before') await checkScreen(tv);
    for (const [view, page] of [['cab', cab], ['tv', tv]]) {
      if (stage !== 'before') {
        expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth
          && document.documentElement.scrollHeight <= innerHeight)).toBe(true);
      }
      const png = await page.screenshot({ path: output(`${stage}-${view}-${name}.png`) });
      expect([png.readUInt32BE(16), png.readUInt32BE(20)]).toEqual([size.width, size.height]);
    }
  }
}

test('R13 starts once, runs both directions with freight and completes on cab and TV',
  async ({ page: cab, context }) => {
    test.setTimeout(90_000);
    const live = await launchMaryport(settings);
    const tv = await context.newPage();
    const posts = [];
    context.on('request', request => {
      if (request.method() === 'POST' && request.url().endsWith('/api/cab')) posts.push(request.postDataJSON().action);
    });
    try {
      await connect(cab, tv, live);
      for (const page of [cab, tv]) {
        await expect(calls(page).locator('th')).toHaveText([
          'Up to Workington', 'Down to Carlisle', 'Up to Workington', 'Down to Carlisle', 'Up to Workington',
        ]);
        const first = call(page, 'up-open');
        await expect(first.locator('td:last-child')).toHaveText('At platform');
        await expect(first.locator('td:first-of-type time')).toHaveText('16:31:15');
        await expect(first.locator('td:nth-child(3) time')).toHaveText('—');
      }
      await press(cab, '#live-start', 'start');
      await expect(cab.locator('button:visible')).toHaveText('Emergency stop');
      // The opening shunt occupies the Up route. The board must explain
      // the wait and eventually replace it with a real, late departure.
      await expect(call(cab, 'up-open').locator('td:last-child')).toContainText(/Waiting.*(conflict|occupied|route)/i);
      await expect(call(tv, 'up-open').locator('td:last-child')).toContainText(/\d+s late/);
      await expect(call(tv, 'down-1-in').locator('td:last-child')).toContainText(/At platform.*Stopped for \d+s/, { timeout: 16_000 });
      await capture(cab, tv, 'running');
      await expect(cab.locator('#live-recording')).toBeVisible({ timeout: 45_000 });
      const end = await live.state();
      expect(end.status).toBe('complete');
      expect(end.state.railway.locks).toEqual({});
      const { operating_session: timetable } = end;
      expect(timetable.movements).toHaveLength(13);
      expect(timetable.movements.every(m => m.status === 'completed')).toBe(true);
      expect(posts).toEqual(['start']);
      await writeFile(output('timetable.json'), JSON.stringify(timetable, null, 2) + '\n');
      const movement = id => timetable.movements.find(m => m.id === id);
      const opening = movement('up-open');
      expect(opening.departed_tick).toBeGreaterThan(opening.due_tick);
      for (const page of [cab, tv]) {
        await expect(page.locator('#service-progress')).toHaveText('9 / 9 complete');
        await expect(page.locator('#layout-clock')).toHaveText(timeAt(timetable.tick));
        await expect(page.locator('#service-tables tr[data-state="completed"]')).toHaveCount(9);
        await expect(call(page, 'up-open').locator('td:last-child')).toContainText(opening.wait_reason);
        await expect(call(page, 'up-open').locator('td:nth-child(3) time')).toHaveText(timeAt(opening.departed_tick));
        for (const key of ['down-1', 'up-1', 'down-2', 'up-2']) {
          const arrival = movement(key + '-in'), departure = movement(key + '-out');
          expect(departure.locomotive).toBe(arrival.locomotive);
          expect(departure.departed_tick - arrival.arrived_tick).toBeGreaterThanOrEqual(15);
          const row = call(page, arrival.id);
          await expect(row.locator('td:nth-child(2) time')).toHaveText([timeAt(arrival.due_arrival_tick), timeAt(departure.due_tick)]);
          await expect(row.locator('td:nth-child(3) time')).toHaveText([timeAt(arrival.arrived_tick), timeAt(departure.departed_tick)]);
        }
        for (const move of timetable.movements.filter(m => m.locomotive === 'shunter')) {
          const actual = page.locator(`#freight-moves tr[data-movement="${move.id}"] td:nth-child(3) time`);
          await expect(actual).toHaveText([timeAt(move.departed_tick), timeAt(move.arrived_tick)]);
        }
      }
      await capture(cab, tv, 'complete');
      await press(cab, '#live-reset', 'reset');
      await expect(cab.locator('button:visible')).toHaveText('Start Automation');
      await expect(tv.locator('#service-progress')).toHaveText('Ready to start');
    } finally {
      await live.close();
    }
  });

test('R13 automated cab and TV show emergency stop, fresh recovery and lost connection',
  async ({ page: cab, context }) => {
    const live = await launchMaryport({ ...settings, tickMs: 250 });
    const tv = await context.newPage();
    try {
      await connect(cab, tv, live);
      await press(cab, '#live-start', 'start');
      await expect.poll(async () => (await live.state()).state.railway.locomotives.some(t => t.speed_mm_per_tick > 0)).toBe(true);
      const latched = await press(cab, '#live-emergency-stop', 'emergency_stop');
      expect(Object.keys(latched.state.railway.locks).length).toBeGreaterThan(0);
      for (const page of [cab, tv]) {
        await expect(page.locator('#emergency-status')).toBeInViewport();
        await expect(page.locator('#emergency-detail')).toContainText('Standstill verified');
        await expect(page.locator('#freight-moves tr').first()).toContainText('Emergency stop');
        await expect(page.locator('#live-start')).toBeHidden();
      }
      const held = await live.state();
      expect(held.state.railway.locks).toEqual(latched.state.railway.locks);
      expect(held.state.railway.locomotives.every(t => t.speed_mm_per_tick === 0)).toBe(true);
      expect(held.state.route_signals.every(s => s.aspect === 'red' && !s.restricted)).toBe(true);
      await expect(tv.locator('#live-reset-emergency-stop')).toBeHidden();
      // A plausible old signal frame still names the Up train at the
      // Down platform starter. Both screens must reject it and inhibit reset.
      held.state.route_signals.find(s => s.id === 'ms47').locomotive = 'passenger';
      held.revision += 100;
      await context.route('**/api/state', route => route.fulfill({ json: held }));
      for (const page of [cab, tv]) {
        await expect(page.locator('#service-progress')).toContainText('Connection lost');
        await expect(page.locator('#layout-conditions')).toContainText('Last received');
      }
      await expect(cab.locator('#live-reset-emergency-stop')).toBeDisabled();
      await expect(tv.locator('#signal-targets [data-head="ms47"]')).toHaveAttribute('data-detail', /Unavailable/);
      await context.unroute('**/api/state');
      await expect(cab.locator('#live-reset-emergency-stop')).toBeEnabled();
      await press(cab, '#live-reset-emergency-stop', 'reset_emergency_stop');
      await expect(tv.locator('#emergency-status')).toBeHidden();
      await expect.poll(async () => (await live.state()).state.railway.locomotives.some(t => t.speed_mm_per_tick > 0)).toBe(true);
      await context.route('**/api/state', route => route.abort());
      await expect(cab.locator('#service-progress')).toContainText('Connection lost');
      await expect(cab.locator('#live-emergency-stop')).toBeDisabled();
      await expect(tv.locator('#service-progress')).toContainText('Connection lost');
    } finally {
      await live.close();
    }
  });

test('R13 TV keeps the live map and timetable readable at Full HD and 4K',
  async ({ page: cab, context }) => {
    const tv = await context.newPage();
    const previous = await launchMaryport({ args: ['--r13-platform-loop'] });
    try {
      await Promise.all([visit(cab, previous.origin + '/cab'), visit(tv, previous.origin + '/tv')]);
      await expect(cab.locator('#manual-goods')).toBeVisible();
      await expect(tv.locator('#train-panel')).toBeVisible();
      await capture(cab, tv, 'before');
    } finally {
      await previous.close();
    }
    const live = await launchMaryport(settings);
    try {
      await connect(cab, tv, live);
      await capture(cab, tv, 'ready');
      const down = tv.locator('#signal-targets [data-head="ms47"]');
      await down.focus();
      await expect(tv.locator('#signal-tip')).toContainText('MS47 · Down platform starter');
      await expect(tv.locator('#signal-tip')).toContainText('Carlisle');
      await cab.setViewportSize({ width: 412, height: 844 });
      await expect(cab.locator('#live-start')).toBeInViewport();
      expect(await cab.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true);
      await cab.screenshot({ path: output('ready-cab-phone.png'), fullPage: true });
      await press(cab, '#live-start', 'start');
      await cab.locator('#freight-moves tr').last().scrollIntoViewIfNeeded();
      await expect(cab.locator('#live-emergency-stop')).toBeInViewport({ ratio: 1 });
    } finally {
      await live.close();
    }
  });
