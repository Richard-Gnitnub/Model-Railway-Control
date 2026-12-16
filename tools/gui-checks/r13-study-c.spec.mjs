import { fileURLToPath } from 'node:url';
import { expect, test, visit, reload, closePage } from './coverage-fixture.mjs';
import { launchMaryport } from './support.mjs';

const settings = { args: ['--r13-study-c'], tickMs: 180 };
const capture = name => fileURLToPath(new URL(`../../target/displays/r13-study-c-${name}.png`, import.meta.url));
const head = (page, id) => page.locator(`#signal-targets button[data-head="${id}"]`);
const row = (page, id) => page.locator(`#route-signals [data-signal="${id}"]`);

// Physical signals from Study C plus the two R13 lift-out entries.
const names = {
  ms48: 'MS48 · Down home',
  ms14: 'MS14 · Up home',
  ms18: 'MS18 · Up Through starter',
  ms47: 'MS47 · Down platform starter',
  'platform-up': 'MS31 · Up platform starter',
  'down-circuit': 'MS45 · Down Through starter',
  'disc-32': '32 · Top disc at 34B',
  'workington-shunt': '35 · Bottom disc at 34B',
  'goods-exit': '36 · Top disc at 34A',
  'disc-33': '33 · Bottom disc at 34A',
  'up-lift-out': 'Up lift-out entry',
  'down-lift-out': 'Down lift-out entry',
};
const routes = {
  'disc-32': 'Along the Up Main towards the station',
  'workington-shunt': 'Across to the Up siding',
  'goods-exit': 'Straight into the headshunt',
  'disc-33': 'Across to the Up Main towards Workington',
};

// Read the painted stripe under each actual hit area. Red must extend to
// both sides of the disc, horizontally at Stop and diagonally for Shunt.
async function stripe(page, id, indication) {
  const pixels = await head(page, id).evaluate(button => {
    const canvas = document.querySelector('#diagram');
    const bounds = canvas.getBoundingClientRect();
    const box = button.getBoundingClientRect();
    const x = box.x + box.width / 2 - bounds.x;
    const y = box.y + box.height / 2 - bounds.y;
    const red = (dx, dy) => {
      const [r, g] = canvas.getContext('2d').getImageData(
        Math.floor((x + dx) * devicePixelRatio), Math.floor((y + dy) * devicePixelRatio), 1, 1).data;
      return r - g > 80;
    };
    return [red(-5, 0), red(5, 0), red(-4, -4), red(4, 4)];
  });
  const stop = indication === 'Stop';
  const shunt = indication === 'Shunt';
  expect(pixels, id).toEqual([stop, stop, shunt, shunt]);
}

async function checkPlan(page) {
  await expect(page.locator('#surface[data-study-c]')).toHaveCount(1);
  await expect(page.locator('#signal-targets button')).toHaveCount(12);
  await expect(page.locator('#route-signals [data-signal]')).toHaveCount(13);
  await expect(page.locator('#north-stops')).toBeHidden();
  await expect(head(page, 'goods-entry')).toHaveCount(0);
  await expect(row(page, 'goods-entry')).toHaveAttribute('data-kind', 'pickup');
  const tip = page.locator('#signal-tip');
  for (const [id, name] of Object.entries(names)) {
    const target = head(page, id);
    await expect(target).toHaveAccessibleName(name);
    await expect(row(page, id).locator('strong')).toHaveAttribute('title', new RegExp(name));
    await target.hover();
    await expect(tip).toBeVisible();
    await expect(tip.locator('strong')).toHaveText(name);
    await expect(tip).toContainText('Stop');
    if (routes[id]) {
      await expect(row(page, id)).toHaveAttribute('data-kind', 'disc');
      await expect(tip.locator('span')).toHaveText(routes[id] + ' · Disc · Stop');
      await stripe(page, id, 'Stop');
    }
  }
  await page.mouse.move(0, 0);
  for (const [top, bottom] of [['disc-32', 'workington-shunt'], ['goods-exit', 'disc-33']]) {
    const a = await head(page, top).boundingBox();
    const b = await head(page, bottom).boundingBox();
    expect(a.x + a.width / 2).toBeCloseTo(b.x + b.width / 2, 1);
    expect(a.y + a.height).toBeLessThanOrEqual(b.y + .1);
    await head(page, top).focus();
    await expect(tip.locator('strong')).toHaveText(names[top]);
    await page.keyboard.press('Tab');
    await expect(head(page, bottom)).toBeFocused();
    await expect(tip.locator('strong')).toHaveText(names[bottom]);
    const box = await tip.boundingBox();
    expect(box.x >= a.x + a.width || box.x + box.width <= a.x ||
      box.y + box.height <= a.y || box.y >= b.y + b.height, top).toBeTruthy();
    await page.keyboard.press('Escape');
    await expect(tip).toBeHidden();
  }
  const east = await head(page, 'up-lift-out').boundingBox();
  const north = await head(page, 'down-lift-out').boundingBox();
  expect(north.y + north.height).toBeLessThan(east.y);
  expect(north.x).toBeGreaterThan(east.x);
}

// Sample the canvas inside the interactive target. Moving only the button
// must not leave the actual lamp behind at the station throat.
async function lamp(page, id, aspect) {
  const lit = await head(page, id).evaluate(button => {
    const canvas = document.querySelector('#diagram');
    const map = canvas.getBoundingClientRect();
    const box = button.getBoundingClientRect();
    const sx = canvas.width / map.width;
    const sy = canvas.height / map.height;
    const pixels = canvas.getContext('2d').getImageData(
      (box.left - map.left) * sx, (box.top - map.top) * sy, box.width * sx, box.height * sy).data;
    const lamps = new Set();
    for (let i = 0; i < pixels.length; i += 4) {
      const r = pixels[i], g = pixels[i + 1], b = pixels[i + 2];
      if (r > 220 && g < 135 && b < 160) lamps.add('red');
      if (r < 135 && g > 210 && b < 180) lamps.add('green');
    }
    return [...lamps];
  });
  expect(lit, id).toEqual(aspect === 'unavailable' ? [] : [aspect]);
}

// Locate the post independently on the accepted SVG using the browser's
// length measurement. Both the stem and the passing train must touch it.
async function postLocation(page) {
  await page.goto(new URL('../tv-display/maryport-r13.svg', import.meta.url).href);
  return page.locator('#down-east').evaluate(rail => {
    const { x, y } = rail.getPointAtLength(rail.getTotalLength() * 3200 / 4763);
    return { x, y };
  });
}

async function atPost(page, post, expected) {
  const found = await page.locator('#diagram').evaluate((canvas, { post, expected }) => {
    const { left, top, width, height } = canvas.getBoundingClientRect();
    const scale = Math.min((width - 48) / 3340, (height - 32) / 2750);
    const px = width / 2 + (post.x - 1670) * scale;
    const py = height / 2 + (post.y - 1375) * scale;
    // Canvas pixels alone cannot tell us when a floating tooltip hides
    // the passing train. Keep the rail clear on both sides of the stem.
    const tip = document.querySelector('#signal-tip').getBoundingClientRect();
    if (left + px + 8 > tip.left && left + px - 8 < tip.right
        && top + py + 24 > tip.top && top + py - 24 < tip.bottom) {
      throw new Error('MS48 tooltip obscures passage at the post');
    }
    const x = px * devicePixelRatio;
    const y = py * devicePixelRatio;
    const pixels = canvas.getContext('2d').getImageData(Math.round(x) - 3, Math.round(y) - 3, 6, 6).data;
    const color = expected === 'stem' ? [85, 113, 124] : [131, 198, 255];
    for (let i = 0; i < pixels.length; i += 4) {
      if (color.every((value, channel) => Math.abs(pixels[i + channel] - value) < 12)) return true;
    }
    return false;
  }, { post, expected });
  expect(found, expected + ' at MS48').toBe(true);
}

test('R13 Study C keeps MS48 just below 34B on the outer Down approach', async ({ page }) => {
  const post = await postLocation(page);
  const live = await launchMaryport(settings);
  try {
    for (const [view, width, height] of [['tv', 1920, 1080], ['tv', 1366, 768], ['cab', 1280, 800]]) {
      await page.setViewportSize({ width, height });
      await visit(page, live.origin + '/' + view);
      const home = head(page, 'ms48');
      await expect(home).toHaveAccessibleName(names.ms48);
      for (const detailed of [false, true]) {
        if (detailed) await page.locator('#diagram-detail').click();
        await home.hover();
        const tip = page.locator('#signal-tip');
        await expect(tip.locator('strong')).toHaveText(names.ms48);
        await expect(tip).toContainText('From Workington to the platform via T1 · Red · Stop');
        const box = await home.boundingBox();
        const lower = await head(page, 'workington-shunt').boundingBox();
        const gap = box.y - (lower.y + lower.height);
        const outside = lower.x + lower.width / 2 - (box.x + box.width / 2);
        expect(gap).toBeGreaterThan(0);
        expect(gap).toBeLessThan(lower.height);
        expect(outside).toBeGreaterThan(0);
        expect(outside).toBeLessThan(lower.width);
        const tooltip = await tip.boundingBox();
        expect(tooltip.y > lower.y + lower.height || tooltip.x > lower.x + lower.width).toBeTruthy();
        await lamp(page, 'ms48', 'red');
        await atPost(page, post, 'stem');
        if (!detailed) await page.locator('#layout-map').screenshot({ path: capture(`ms48-${view}-${width}`) });
      }
    }
    expect((await live.state()).operating_session.tick).toBe(0);
  } finally {
    await live.close();
  }
});

test('R13 Study C returns MS48 to Stop on passing the post with XO1 still locked', async ({ page }) => {
  const post = await postLocation(page);
  const live = await launchMaryport(settings);
  try {
    await visit(page, live.origin + '/cab');
    await page.locator('#live-start').click();
    await expect(row(page, 'ms48')).toHaveAttribute('data-aspect', 'green', { timeout: 20_000 });

    // Capture two consecutive controller frames, then let each screen paint
    // them at its own pace. The normal browser poll can skip a short tick.
    let before, after;
    await expect.poll(async () => {
      const next = await live.state();
      const front = next.state.railway.locomotives.find(t => t.id === 'passenger');
      if (front.block !== 'down-east') return false;
      if (front.position_mm === 2980) before = next;
      if (front.position_mm === 3280 && before
          && next.state.railway.tick === before.state.railway.tick + 1) after = next;
      return Boolean(after);
    }, { intervals: [35], timeout: 21_000 }).toBe(true);
    const home = snapshot => snapshot.state.route_signals.find(s => s.id === 'ms48');
    const lock = { locomotive: 'passenger', route: 'passenger-via-down' };
    for (const [snapshot, aspect] of [[before, 'green'], [after, 'red']]) {
      expect(home(snapshot)).toMatchObject({ post_distance_mm: 3200, aspect, holds_movement: false });
      const { locks, occupancy } = snapshot.state.railway;
      expect(locks['block:down-t1-xo1']).toMatchObject(lock);
      expect(locks['point:xo1-down']).toMatchObject(lock);
      expect(occupancy['down-t1-xo1']).toBeNull();
    }

    let frame = before;
    await page.route('**/api/state', route => route.fulfill({ json: frame }));
    for (const [view, width, height] of [['tv', 1920, 1080], ['cab', 1280, 800]]) {
      frame = before;
      await page.setViewportSize({ width, height });
      await visit(page, live.origin + '/' + view);
      await head(page, 'ms48').focus();
      const tip = page.locator('#signal-tip');
      for (const [stage, snapshot, aspect, detail] of [
        ['before', before, 'green', 'Green · Proceed'], ['after', after, 'red', 'Red · Stop'],
      ]) {
        frame = snapshot;
        await expect(tip).toContainText(detail);
        await expect(row(page, 'ms48')).toHaveAttribute('data-aspect', aspect);
        await lamp(page, 'ms48', aspect);
        await atPost(page, post, stage === 'before' ? 'stem' : 'passenger');
        await page.locator('#layout-map').screenshot({ path: capture(`ms48-${stage}-${view}`) });
      }
      // Recreate the old indication with all point and block proofs intact.
      frame = structuredClone(after);
      frame.revision++;
      home(frame).aspect = 'green';
      await expect(tip).toContainText('Unavailable');
      await expect(row(page, 'ms48')).toHaveAttribute('data-aspect', 'unavailable');
      await lamp(page, 'ms48', 'unavailable');
    }
  } finally {
    await live.close();
  }
});

test('R13 Study C names twelve heads and runs both opposing lift-out entries on cab and TV',
  async ({ page: tv, context }) => {
    test.setTimeout(65_000);
    const live = await launchMaryport(settings);
    try {
      const cab = await context.newPage();
      const errors = [];
      for (const page of [tv, cab]) page.on('pageerror', error => errors.push(error.message));
      await tv.setViewportSize({ width: 1920, height: 1080 });
      await Promise.all([visit(tv, live.origin + '/tv'), visit(cab, live.origin + '/cab')]);
      for (const page of [tv, cab]) await checkPlan(page);
      await expect(tv.locator('#manual-goods')).toBeHidden();
      await expect(cab.locator('#live-start')).toHaveText('Start signalled timetable');
      expect(await live.state()).toMatchObject({ study_c: true, up_down: true, operating_session: { tick: 0 } });
      await tv.screenshot({ path: capture('plan-tv') });
      await cab.locator('#live-start').click();
      for (const [road, from, home] of [['up', 'Up lift-out from East', 'ms14'],
        ['down', 'Down lift-out from North', 'ms48']]) {
        const id = road + '-lift-out';
        await head(tv, id).focus();
        await expect(tv.locator('#signal-tip')).toContainText(from);
        await expect(tv.locator('#signal-tip')).toContainText('Green · Proceed', { timeout: 16_000 });
        for (const page of [tv, cab]) {
          await expect(row(page, home)).toHaveAttribute('data-aspect', 'green');
          await expect(row(page, id)).toHaveAttribute('data-aspect', 'green');
        }
        if (road === 'up') {
          // Both routes locked. The two trains and the complete signal bank
          // must fit together on a 1080p TV without scrolling the side panel.
          await expect(row(tv, 'goods-exit')).toHaveAttribute('data-aspect', 'green');
          await expect(tv.locator('#route-signals')).toBeInViewport({ ratio: .99 });
          await expect(tv.locator('#trains')).toBeInViewport({ ratio: .99 });
        }
        await tv.screenshot({ path: capture(road + '-tv') });
        await expect(tv.locator('#signal-tip')).toContainText('Red · Stop');
        if (road === 'down') {
          await head(tv, 'ms48').focus();
          await expect(tv.locator('#signal-tip')).toContainText('Green · Proceed');
          await lamp(tv, 'ms48', 'green');
          await expect(tv.locator('#signal-tip')).toContainText('Red · Stop', { timeout: 10_000 });
          await lamp(tv, 'ms48', 'red');
        }
      }
      await expect.poll(async () => (await live.state()).status, { timeout: 35_000 }).toBe('complete');
      for (const page of [tv, cab]) {
        await expect(page.locator('#session-movements tr[data-state="completed"]')).toHaveCount(8);
        await expect(page.locator('#route-signals [data-aspect="red"]')).toHaveCount(13);
      }
      expect(errors).toEqual([]);
    } finally {
      await live.close();
    }
  });

// Browser polling can miss a short crossing. Play the controller's exact
// adjacent states back through the normal cab and TV polling path.
async function passageReplay(cab, live) {
  await visit(cab, live.origin + '/cab');
  await cab.locator('#live-start').click();
  await expect.poll(async () => (await live.state()).status, { timeout: 30_000 }).toBe('complete');
  const response = await cab.request.get(live.origin + '/api/replay');
  expect(response.ok()).toBe(true);
  const { handover } = await response.json();
  const states = handover.steps.map(step => step.state);
  let frame = await live.state();
  await cab.context().route('**/api/state', route => route.fulfill({ json: frame }));
  function show(state) {
    frame = { ...frame, revision: frame.revision + 1, status: 'running', state,
      operating_session: { ...frame.operating_session, tick: state.railway.tick } };
  }
  return { states, show };
}

async function checkIndication(page, id, aspect) {
  await expect(row(page, id)).toHaveAttribute('data-aspect', aspect);
  await head(page, id).focus();
  const tip = page.locator('#signal-tip');
  await expect(tip.locator('strong')).toHaveText(names[id]);
  const detail = aspect === 'unavailable' ? 'Unavailable'
    : aspect === 'red' ? 'Stop' : routes[id] ? 'Shunt' : 'Proceed';
  await expect(tip).toContainText(detail);
  await expect(row(page, id).locator('.signal-aspect')).toContainText(detail);
  if (routes[id]) await stripe(page, id, detail);
  else await lamp(page, id, aspect);
}

test('R13 Study C returns every booked boundary signal to Stop at passage on cab and TV',
  async ({ page: cab, context }) => {
    test.setTimeout(70_000);
    const live = await launchMaryport({ ...settings, tickMs: 100 });
    try {
      const { states, show } = await passageReplay(cab, live);
      const tv = await context.newPage();
      await tv.setViewportSize({ width: 1920, height: 1080 });
      await visit(tv, live.origin + '/tv');
      // Use the leading end, independently of the reported aspect. MS45's
      // train can cross the entire 43 mm turnout in one tick.
      for (const [id, approach, count] of [
        ['workington-shunt', 'up-east', 1], ['goods-exit', 'goods-siding', 2],
        ['platform-up', 'down-platform', 2], ['up-lift-out', 'up-east', 2],
        ['ms14', 'up-north', 2], ['down-circuit', 'down-west', 2], ['down-lift-out', 'down-north', 2],
      ]) {
        const train = routes[id] ? 'shunter' : 'passenger';
        const block = state => state.railway.locomotives.find(loco => loco.id === train).block;
        let passes = 0;
        for (let i = 1; i < states.length; i++) {
          const before = states[i - 1], after = states[i];
          if (block(before) !== approach || block(after) === approach) continue;
          expect(after.railway.tick).toBe(before.railway.tick + 1);
          for (const [state, aspect] of [[before, 'green'], [after, 'red']]) {
            const signal = state.route_signals.find(s => s.id === id);
            expect(signal, id).toMatchObject({ aspect, holds_movement: false, restricted: false });
            expect(state.railway.locks['block:' + signal.protected_block].locomotive).toBe(train);
            show(state);
            await Promise.all([cab, tv].map(async page => {
              await expect(page.locator('#tick')).toHaveText(String(state.railway.tick));
              await checkIndication(page, id, aspect);
            }));
          }
          passes++;
        }
        expect(passes, id).toBe(count);
      }
    } finally {
      await live.close();
    }
  });

test('R13 Study C rejects a green behind the train after the protected block clears', async ({ page }) => {
  const live = await launchMaryport({ ...settings, tickMs: 100 });
  try {
    const { states, show } = await passageReplay(page, live);
    for (const [id, tick] of [['workington-shunt', 26], ['platform-up', 40]]) {
      // The tail is clear of the protected block but the route remains
      // locked. Changing only the aspect must never invite a second move.
      const state = states.find(s => s.railway.tick === tick);
      const damaged = structuredClone(state);
      const signal = damaged.route_signals.find(s => s.id === id);
      expect(signal).toMatchObject({ aspect: 'red', proof: 'ready', clear_sample_tick: tick });
      expect(state.railway.occupancy[signal.protected_block]).toBeNull();
      expect(state.railway.locks['block:' + signal.protected_block].route).toBe(signal.route);
      show(state);
      await expect(page.locator('#tick')).toHaveText(String(tick));
      await checkIndication(page, id, 'red');
      signal.aspect = 'green';
      show(damaged);
      await checkIndication(page, id, 'unavailable');
    }
  } finally {
    await live.close();
  }
});

async function placeOrders(cab, orders) {
  const order = cab.locator('#manual-goods');
  for (const action of orders) {
    await expect(order).toHaveAttribute('data-operation', action, { timeout: 12_000 });
    await order.click();
  }
}

test('R13 Study C shows discs 35 and 36 for manual shunts and keeps pickup separate', async ({ page: cab }) => {
  test.setTimeout(70_000);
  const live = await launchMaryport(settings);
  try {
    await visit(cab, live.origin + '/cab');
    const guidance = cab.locator('#manual-guidance');
    const release = cab.locator('#live-release');
    await expect(cab.locator('#manual-goods')).toHaveText('Start manual goods');
    for (const [orders, signal, step] of [
      [['start', 'face_siding', 'set_out'], 'workington-shunt', 95],
      [['uncouple', 'face_headshunt', 'withdraw'], 'goods-exit', 84],
      [['face_wagon', 'collect'], 'goods-entry', 32],
      [['couple', 'request_return'], 'goods-exit', 84],
    ]) {
      await placeOrders(cab, orders);
      await cab.locator('#live-acquire').click();
      await expect(cab.locator('#live-speed')).toBeEnabled();
      const { leases } = (await live.state()).state;
      expect(leases.passenger.owner).toBe('automation');
      expect(leases.shunter.owner).toBe('manual');
      for (const id of Object.keys(routes)) {
        const indication = id === signal ? 'Shunt' : 'Stop';
        await expect(row(cab, id).locator('.signal-aspect')).toContainText(indication);
        await stripe(cab, id, indication);
      }
      if (signal === 'goods-entry') {
        await expect(row(cab, signal)).toHaveAttribute('data-restricted', '');
        await expect(guidance).toContainText('Restricted pickup');
      } else {
        await expect(guidance).toContainText(names[signal]);
        await head(cab, signal).focus();
        await expect(cab.locator('#signal-tip span')).toHaveText(routes[signal] + ' · Disc · Shunt');
      }
      if (orders[0] !== 'couple') await cab.screenshot({ path: capture(signal + '-cab'), fullPage: true });
      await cab.locator('#live-speed').fill(String(step));
      await cab.locator('#live-apply-speed').click();
      await expect.poll(async () => (await live.state()).state.railway.locomotives
        .find(train => train.id === 'shunter').speed_mm_per_tick).toBeGreaterThan(0);
      await expect(release).toBeEnabled({ timeout: 20_000 });
      await release.click();
    }
    await expect(cab.locator('#live-recording')).toBeVisible({ timeout: 20_000 });
    await expect(cab.locator('#session-movements tr[data-state="completed"]')).toHaveCount(8);
  } finally {
    await live.close();
  }
});

test('R13 Study C rejects missing, crossed and falsely cleared signals', async ({ browser }) => {
  const live = await launchMaryport(settings);
  const page = await browser.newPage({ hasTouch: true, deviceScaleFactor: 2, viewport: { width: 1100, height: 800 } });
  try {
    // Freeze a genuine clearance before corrupting individual fields in the
    // browser's copy. A train must never inherit a stale invitation to shunt.
    await visit(page, live.origin + '/cab');
    await placeOrders(page, ['start', 'face_siding', 'set_out']);
    const take = page.locator('#live-acquire');
    await expect(take).toBeEnabled();
    const cleared = await live.state();
    let frame = cleared;
    await page.route('**/api/state', route => route.fulfill({ json: frame }));
    await reload(page);
    await head(page, 'workington-shunt').tap();
    const tip = page.locator('#signal-tip');
    await expect(tip).toContainText('Disc · Shunt');
    await stripe(page, 'workington-shunt', 'Shunt');
    const signals = cleared.state.route_signals;
    const replace = (id, change) => signals.map(s => s.id === id ? { ...s, ...change } : s);
    const withSignals = route_signals => ({ state: { ...cleared.state, route_signals } });
    const exit = { ...signals.find(s => s.id === 'down-lift-out'), id: 'false-exit', aspect: 'green',
      approach_block: 'down-ne-liftout', protected_block: 'down-east' };
    for (const fault of [
      { study_c: undefined }, { up_down: undefined },
      withSignals(signals.filter(s => s.id !== 'ms14')),
      withSignals(signals.filter(s => s.id !== 'ms48')),
      withSignals(replace('ms48', { approach_block: 'up-east' })),
      withSignals(replace('ms48', { post_distance_mm: undefined })),
      withSignals(replace('ms48', { post_distance_mm: 4763 })),
      withSignals(replace('ms14', { post_distance_mm: 3200 })),
      withSignals(signals.filter(s => s.id !== 'up-lift-out')),
      withSignals([...signals, exit]),
      withSignals(replace('down-lift-out', { approach_block: 'down-east' })),
      withSignals(replace('disc-32', { aspect: 'green' })),
      withSignals(replace('goods-exit', { protected_block: 'xo3-lead' })),
      withSignals(replace('workington-shunt', { id: 'disc-32' })),
      withSignals(replace('workington-shunt', { clear_sample_tick: null })),
      withSignals(replace('workington-shunt', { proof: 'feedback_lost' })),
      withSignals(replace('workington-shunt', { points: [] })),
      { state: { ...cleared.state, railway: { ...cleared.state.railway, locks: {} } } },
    ]) {
      frame = { ...cleared, ...fault, revision: frame.revision + 1 };
      await expect(tip).toContainText('Unavailable');
      await expect(page.locator('#route-signals [data-aspect="unavailable"]')).toHaveCount(13);
      await stripe(page, 'workington-shunt', 'Unavailable');
      await expect(take).toBeDisabled();
      await expect(head(page, 'false-exit')).toHaveCount(0);
      frame = { ...cleared, revision: frame.revision + 1 };
      await expect(tip).toContainText('Disc · Shunt');
      await expect(take).toBeEnabled();
    }
  } finally {
    await closePage(page);
    await live.close();
  }
});
