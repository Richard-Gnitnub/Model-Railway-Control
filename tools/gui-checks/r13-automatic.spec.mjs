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
const head = (page, id) => page.locator(`#signal-targets [data-head="${id}"]`);
const signal = (state, id) => state.route_signals.find(s => s.id === id);
const timeAt = tick => new Date(Date.UTC(2026, 2, 21, 16, 30, 3 * tick)).toISOString().slice(11, 19);

// Reviewed bookings in three-second ticks from 16:30. The last column
// adds the PR #72 running time, including its 33-tick Down approach for
// a 17-tick overlap with the preceding Up exit. Both cycles now repeat.
const fiveMinutePlan = [
  // movement, booked start, booked finish, expected actual finish
  ['goods-set-out', 0, 40, 39],
  ['up-open', 40, 61, 60],
  ['goods-withdraw', 41, 66, 65],
  ['down-1-in', 43, 78, 76],
  ['goods-pickup', 71, 127, 126],
  ['down-1-out', 93, 105, 104],
  ['up-1-in', 105, 125, 124],
  ['goods-return', 130, 155, 154],
  ['up-1-out', 140, 161, 160],
  ['down-2-in', 143, 178, 176],
  ['down-2-out', 193, 205, 204],
  ['up-2-in', 205, 225, 224],
  ['up-2-out', 240, 261, 260],
];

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
        await expect(first.locator('td:first-of-type time')).toHaveText('16:32:00');
        await expect(first.locator('td:nth-child(3) time')).toHaveText('—');
        await expect(calls(page).locator('td:nth-child(2) time')).toHaveText([
          '16:32:00', '16:33:54', '16:34:39', '16:36:15', '16:37:00',
          '16:38:54', '16:39:39', '16:41:15', '16:42:00',
        ]);
      }
      await press(cab, '#live-start', 'start');
      await expect(cab.locator('button:visible')).toHaveText('Emergency stop');
      await expect(call(tv, 'down-1-in').locator('td:last-child')).toContainText(/At platform.*Stopped for \d+s/, { timeout: 24_000 });
      await capture(cab, tv, 'running');
      await expect(cab.locator('#live-recording')).toBeVisible({ timeout: 55_000 });
      const end = await live.state();
      expect(end.status).toBe('complete');
      expect(end.state.railway.locks).toEqual({});
      const { operating_session: timetable } = end;
      expect(timetable.edition).toBe('five_minute');
      expect(timetable.movements).toHaveLength(13);
      expect(timetable.movements.every(m => m.status === 'completed')).toBe(true);
      expect(posts).toEqual(['start']);
      await writeFile(output('timetable.json'), JSON.stringify(timetable, null, 2) + '\n');
      const movement = id => timetable.movements.find(m => m.id === id);
      const opening = movement('up-open');
      expect(timetable.tick).toBe(260);
      expect(timetable.movements.map(m => [m.id, m.due_tick, m.due_arrival_tick, m.arrived_tick])).toEqual(fiveMinutePlan);
      for (const m of timetable.movements) {
        expect(m.departed_tick, m.id).toBe(m.due_tick);
        expect(m.wait_reason, m.id).toBeNull();
      }
      for (const page of [cab, tv]) {
        await expect(page.locator('#service-progress')).toHaveText('9 / 9 complete');
        await expect(page.locator('#layout-clock')).toHaveText(timeAt(timetable.tick));
        await expect(page.locator('#service-tables tr[data-state="completed"]')).toHaveCount(9);
        await expect(page.locator('#service-tables')).not.toContainText(/late|Last wait/i);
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
          const row = page.locator(`#freight-moves tr[data-movement="${move.id}"]`);
          await expect(row.locator('td:nth-child(2) time')).toHaveText([timeAt(move.due_tick), timeAt(move.due_arrival_tick)]);
          await expect(row.locator('td:nth-child(3) time')).toHaveText([timeAt(move.departed_tick), timeAt(move.arrived_tick)]);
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

test('R13 holds the opening Up for a delayed shunt before resuming the five-minute timetable',
  async ({ page: cab, context }) => {
    test.setTimeout(90_000);
    const live = await launchMaryport({ ...settings, tickMs: 150 });
    const tv = await context.newPage();
    try {
      await connect(cab, tv, live);
      await press(cab, '#live-start', 'start');
      // Standstill freezes the railway clock. Two genuine braking and
      // acceleration cycles put the shunt over its allowance, giving both
      // displays several ticks to show the conflict before departure.
      for (let i = 0; i < 2; i++) {
        await expect.poll(async () => {
          const { state } = await live.state();
          return state.railway.locomotives.find(t => t.id === 'shunter').speed_mm_per_tick;
        }, { intervals: [60] }).toBe(180);
        const stopped = await press(cab, '#live-emergency-stop', 'emergency_stop');
        await expect(cab.locator('#emergency-detail')).toContainText('Standstill verified');
        const held = await live.state();
        expect(held.state.railway.locks).toEqual(stopped.state.railway.locks);
        expect(held.state.railway.locomotives.every(t => t.speed_mm_per_tick === 0)).toBe(true);
        await press(cab, '#live-reset-emergency-stop', 'reset_emergency_stop');
      }
      let waiting;
      await Promise.all([
        expect.poll(async () => {
          waiting = await live.state();
          return waiting.operating_session.movements.find(m => m.id === 'up-open').status;
        }, { intervals: [60], timeout: 12_000 }).toBe('waiting'),
        ...[cab, tv].map(page => expect(call(page, 'up-open').locator('td:last-child'))
          .toContainText(/Waiting.*\d+s late.*Route conflict/i, { timeout: 12_000 })),
      ]);
      expect(signal(waiting.state, 'platform-up').aspect).toBe('red');
      for (const resource of ['block:up-east', 'block:xo3-lead', 'block:goods-siding', 'point:xo3-main', 'point:xo3-yard']) {
        expect(waiting.state.railway.locks[resource]).toMatchObject({ locomotive: 'shunter', route: 'up-to-siding' });
      }
      await Promise.all([cab.screenshot({ path: output('delayed-cab-1080p.png') }),
        tv.screenshot({ path: output('delayed-tv-1080p.png') })]);
      await expect(cab.locator('#live-recording')).toBeVisible({ timeout: 65_000 });
      const end = await live.state();
      expect(end.status).toBe('complete');
      expect(end.state.railway.locks).toEqual({});
      const { movements } = end.operating_session;
      expect(movements).toHaveLength(13);
      expect(movements.every(m => m.status === 'completed')).toBe(true);
      const opening = movements.find(m => m.id === 'up-open');
      expect(opening.due_tick).toBe(40);
      expect(opening.departed_tick).toBeGreaterThan(opening.due_tick);
      expect(opening.departed_tick).toBe(movements.find(m => m.id === 'goods-set-out').arrived_tick);
      expect(opening.wait_reason).toBe('Route conflict');
      for (const page of [cab, tv]) {
        await expect(page.locator('#service-progress')).toHaveText('9 / 9 complete');
        const row = call(page, 'up-open');
        await expect(row.locator('td:nth-child(2) time')).toHaveText('16:32:00');
        await expect(row.locator('td:nth-child(3) time')).toHaveText(timeAt(opening.departed_tick));
        await expect(row.locator('td:last-child')).toContainText(opening.wait_reason);
        await expect(row.locator('td:last-child')).toContainText(`${3 * (opening.departed_tick - opening.due_tick)}s late`);
      }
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
      // Each live update replaces the rows. Find and scroll the current
      // last row in one browser task, then check the refreshed timetable.
      await cab.locator('#freight-moves').evaluate(body => {
        body.lastElementChild.scrollIntoView({ block: 'center', behavior: 'instant' });
      });
      const last = cab.locator('#freight-moves tr').last();
      await expect(last).toHaveAttribute('data-movement', 'goods-return');
      await expect(last).toBeInViewport({ ratio: 1 });
      await expect(cab.locator('#live-emergency-stop')).toBeInViewport({ ratio: 1 });
    } finally {
      await live.close();
    }
  });

test('R13 separates platform stop markers from both starter posts at 1080p and 4K',
  async ({ page: tv }) => {
    const live = await launchMaryport({ ...settings, tickMs: 3000 });
    try {
      await visit(tv, live.origin + '/tv');
      await expect(tv.locator('#service-progress')).toHaveText('Ready to start');
      for (const [name, size] of [['1080p', hd], ['4k', uhd]]) {
        await tv.setViewportSize(size);
        await checkScreen(tv);
        // Surveyed R13 platform ends and the two points 135 mm beyond
        // them on the curved departure tracks. Inspect the actual drawing.
        for (const [id, joint, post] of [['platform-up', 1046.29, 913.89], ['ms47', 2293.71, 2426.11]]) {
          await expect(head(tv, id)).toHaveAttribute('data-detail', /135 mm beyond platform stop marker S.*Red · Stop/);
          const { gold, lampX } = await head(tv, id).evaluate((target, joint) => {
            const canvas = document.querySelector('#diagram');
            const rect = canvas.getBoundingClientRect(), box = target.getBoundingClientRect();
            const scale = Math.min((rect.width - 48) / 3340, (rect.height - 32) / 2750);
            const left = (rect.width - scale * 3340) / 2, top = (rect.height - scale * 2750) / 2;
            const sx = scale * canvas.width / rect.width, sy = scale * canvas.height / rect.height;
            const { data } = canvas.getContext('2d').getImageData(
              left * canvas.width / rect.width + (joint - 35) * sx,
              top * canvas.height / rect.height + 75 * sy, 70 * sx, 105 * sy);
            let gold = 0;
            for (let i = 0; i < data.length; i += 4) {
              if (data[i] > 240 && data[i + 1] > 210 && data[i + 2] > 100 && data[i + 2] < 130) gold++;
            }
            return { gold, lampX: (box.left + box.width / 2 - rect.left - left) / scale };
          }, joint);
          expect(gold, id).toBeGreaterThan(30);
          // Allow for lateral displacement of the housing and its chevron,
          // but reject posts at the marker, turnout or mirrored offset.
          expect(Math.abs(lampX - post), id).toBeLessThan(70);
          await lamps(tv, id, 'red');
        }
        await tv.screenshot({ path: output(`platform-stops-${name}.png`) });
      }
    } finally {
      await live.close();
    }
  });

// Check the actual canvas under a tooltip, independently of the wording.
// Bright white pixels on a junction head belong to the five feather lamps.
async function lamps(tv, id, aspect, feather = false) {
  const observed = await head(tv, id).evaluate(target => {
    const canvas = document.querySelector('#diagram');
    const map = canvas.getBoundingClientRect(), box = target.getBoundingClientRect();
    const sx = canvas.width / map.width, sy = canvas.height / map.height;
    const { data, width, height } = canvas.getContext('2d').getImageData(
      (box.left - map.left) * sx, (box.top - map.top) * sy, box.width * sx, box.height * sy);
    const colours = new Set(), white = new Set();
    for (let i = 0; i < data.length; i += 4) {
      const r = data[i], g = data[i + 1], b = data[i + 2];
      if (r > 220 && g < 130 && b < 150) colours.add('red');
      if (r < 130 && g > 215 && b < 175) colours.add('green');
      if (r > 240 && g > 207 && g < 230 && b < 85) colours.add('yellow');
      if (i / 4 < width * height / 2 && r > 240 && g > 240 && b > 230) white.add(i / 4);
    }
    // Count distinct white lights, increasing in height towards the right.
    const bulbs = [];
    for (const start of white) {
      const adjacent = [start];
      while (adjacent.length) {
        const n = adjacent.pop();
        if (white.delete(n)) adjacent.push(n - 1, n + 1, n - width, n + width);
      }
      bulbs.push([start % width, Math.floor(start / width)]);
    }
    return { colours: [...colours], bulbs };
  });
  expect(observed.colours, id).toEqual(aspect ? [aspect] : []);
  expect(observed.bulbs, id).toHaveLength(feather ? 5 : 0);
  observed.bulbs.slice(1).forEach(([x, y], i) => {
    expect(x).toBeLessThan(observed.bulbs[i][0]);
    expect(y).toBeGreaterThan(observed.bulbs[i][1]);
  });
}

test('R13 Study D shows proved cautions and a platform feather and rejects false clearances',
  async ({ page: cab, context }) => {
    test.setTimeout(115_000);
    const live = await launchMaryport(settings);
    try {
      await visit(cab, live.origin + '/cab');
      await press(cab, '#live-start', 'start');
      // Keep the live timetable, clock and train positions together for each capture.
      const samples = {};
      await expect.poll(async () => {
        const snapshot = await live.state();
        for (const id of ['ms48', 'ms14']) {
          if (signal(snapshot.state, id).aspect === 'yellow') samples[id] ??= snapshot;
        }
        return Object.keys(samples).length;
      }, { intervals: [60], timeout: 40_000 }).toBe(2);
      await expect(cab.locator('#live-recording')).toBeVisible({ timeout: 55_000 });
      const response = await cab.request.get(live.origin + '/api/replay');
      expect(response.ok()).toBe(true);
      const { handover, operating_session: timetable } = await response.json();
      expect(timetable.edition).toBe('five_minute');
      expect(timetable).toEqual((await live.state()).operating_session);
      const states = handover.steps.map(step => step.state);
      // A single tick can be shorter than one display poll. Present those
      // transitions from the actual journal through the TV's normal API.
      let frame = await live.state();
      function show(snapshot, state = snapshot.state) {
        frame = { ...snapshot, revision: frame.revision + 1, state,
          operating_session: { ...snapshot.operating_session, tick: state.railway.tick } };
      }
      const tv = await context.newPage();
      await tv.route('**/api/state', route => route.fulfill({ json: frame }));
      await visit(tv, live.origin + '/tv');
      const tip = tv.locator('#signal-tip');
      for (const [id, count] of Object.entries({
        'down-lift-out': 3, 'up-lift-out': 3, ms48: 3, ms14: 3, ms18: 3, 'down-circuit': 3, ms47: 2, 'platform-up': 2,
      })) {
        await expect(head(tv, id)).toHaveAttribute('data-detail', new RegExp(count + ' aspects · Red · Stop'));
      }
      const short = states.find(s => signal(s, 'down-lift-out').aspect === 'yellow');
      expect(signal(short, 'down-lift-out')).toMatchObject({ route: 'down-approach', points: [] });
      show(samples.ms48, short);
      await head(tv, 'down-lift-out').focus();
      await expect(tip).toContainText('Yellow · Caution. Prepare to stop at MS48');
      await expect(head(tv, 'ms48')).toHaveAttribute('data-detail', /Red · Stop/);
      await lamps(tv, 'down-lift-out', 'yellow');
      await tv.keyboard.press('Escape');
      for (const [home, next, feather] of [['ms48', 'MS47', false], ['ms14', 'MS31', true]]) {
        const snapshot = samples[home];
        show(snapshot);
        await head(tv, home).focus();
        await expect(tip).toContainText('Yellow · Caution. Prepare to stop at ' + next);
        await expect(tip).toContainText(feather ? 'Right feather lit for platform' : 'Right feather unlit for Down Through');
        for (const [name, size] of [['1080p', hd], ['4k', uhd]]) {
          await tv.setViewportSize(size);
          await checkScreen(tv);
          await lamps(tv, home, 'yellow', feather);
          await tv.screenshot({ path: output(`study-d-${home}-${name}.png`) });
        }
        const after = states.find(s => s.railway.tick > snapshot.state.railway.tick && signal(s, home).aspect === 'red');
        show(snapshot, after);
        await expect(tip).toContainText('Red · Stop');
        await lamps(tv, home, 'red');
      }
      // Only the observer sees damaged copies. A rejected frame must
      // extinguish the actual indication as well as its open tooltip.
      for (const [id, train, road, protectedRoad, facing, coordinate] of [
        ['platform-up', 'passenger', 'down-platform-south', 'down-t1-xo1', 'a', 390],
        ['ms47', 'passenger-down', 'down-platform-north', 'down-t2-xo2', 'b', 135],
      ]) {
        const nose = state => state.railway.locomotives.find(t => t.id === train);
        const passed = states.findIndex(s => nose(s).block === road
          && (facing === 'a' ? nose(s).position_mm < coordinate : nose(s).position_mm > coordinate));
        expect(passed, id).toBeGreaterThan(0);
        const before = states[passed - 1], after = states[passed];
        expect(nose(before)).toMatchObject({ block: road, facing });
        expect(signal(before, id)).toMatchObject({
          aspect: 'green', approach_block: road, protected_block: protectedRoad, post_distance_mm: 135,
        });
        expect(signal(after, id).aspect).toBe('red');
        const snapshot = facing === 'a' ? samples.ms14 : samples.ms48;
        show(snapshot, before);
        await head(tv, id).focus();
        await expect(tip).toContainText('Green · Proceed');
        await lamps(tv, id, 'green');
        show(snapshot, after);
        await expect(tip).toContainText('Red · Stop');
        await lamps(tv, id, 'red');
        for (const damage of [
          s => { delete signal(s, id).post_distance_mm; },
          s => { signal(s, id).post_distance_mm = 134; },
          s => { signal(s, id).approach_block = 'down-platform'; },
          s => { nose(s).facing = facing === 'a' ? 'b' : 'a'; },
          // Fresh proof and route locks cannot give a second clearance
          // after the nose has passed the post, even by a millimetre.
          s => { nose(s).position_mm = coordinate + (facing === 'a' ? -1 : 1); },
        ]) {
          show(snapshot, before);
          await expect(tip).toContainText('Green · Proceed');
          const damaged = structuredClone(before);
          damage(damaged);
          show(snapshot, damaged);
          await expect(tip).toContainText('Unavailable');
          await expect(tv.locator('#service-progress')).toContainText('Connection lost');
          await lamps(tv, id, null);
        }
      }
      const up = states.find(s => signal(s, 'up-lift-out').aspect === 'green');
      for (const [snapshot, state, id, damage] of [
        [samples.ms14, up, 'ms14', s => { delete signal(s, 'ms14').aspects; }],
        [samples.ms14, up, 'ms14', s => { delete signal(s, 'ms14').feather; }],
        [samples.ms14, up, 'ms14', s => { signal(s, 'ms14').clear_sample_tick--; }],
        [samples.ms14, up, 'ms14', s => { signal(s, 'ms14').aspect = 'green'; delete signal(s, 'ms14').feather; }],
        [samples.ms14, up, 'ms14', s => { signal(s, 'up-lift-out').aspect = 'yellow'; }],
        [samples.ms14, up, 'ms14', s => { signal(s, 'up-lift-out').aspects = 2; }],
        [samples.ms14, up, 'ms14', s => { s.railway.occupancy['down-platform'] = 'passenger-down'; }],
        [samples.ms48, samples.ms48.state, 'ms48', s => { signal(s, 'ms48').feather = true; }],
        [samples.ms48, short, 'down-lift-out', s => { signal(s, 'down-lift-out').aspect = 'green'; }],
        [samples.ms48, short, 'down-lift-out', s => { delete s.railway.locks['block:down-east']; }],
        [samples.ms48, short, 'down-lift-out', s => { s.railway.occupancy['down-east'] = 'shunter'; }],
      ]) {
        show(snapshot, state);
        await head(tv, id).focus();
        await expect(tip).toContainText('Yellow · Caution');
        const bad = structuredClone(state);
        damage(bad);
        show(snapshot, bad);
        await expect(tip).toContainText('Unavailable');
        await expect(tv.locator('#service-progress')).toContainText('Connection lost');
        await lamps(tv, id, null);
      }
    } finally {
      await live.close();
    }
  });
