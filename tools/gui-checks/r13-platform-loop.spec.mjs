import { fileURLToPath } from 'node:url';
import { expect, test, visit, reload } from './coverage-fixture.mjs';
import { launchMaryport } from './support.mjs';

const settings = { args: ['--r13-platform-loop'], tickMs: 100 };
const passenger = state => state.railway.locomotives.find(train => train.id === 'passenger');
const signal = (state, id) => state.route_signals.find(item => item.id === id);
const row = (page, id) => page.locator(`#route-signals [data-signal="${id}"]`);
const head = (page, id) => page.locator(`#signal-targets button[data-head="${id}"]`);

async function drive(cab) {
  const order = cab.locator('#manual-goods');
  await expect(order).toHaveText('Start manual goods');
  for (const [actions, step] of [
    [['start', 'face_siding', 'set_out'], 95],
    [['uncouple', 'face_headshunt', 'withdraw'], 84],
    [['face_wagon', 'collect'], 32],
    [['couple', 'request_return'], 84],
  ]) {
    for (const action of actions) {
      await expect(order).toHaveAttribute('data-operation', action, { timeout: 15_000 });
      await order.click();
    }
    await cab.locator('#live-acquire').click();
    await cab.locator('#live-speed').fill(String(step));
    // Release is also enabled *before* the first throttle demand. Wait
    // for the accepted demand before looking for the end of this move.
    const [response] = await Promise.all([
      cab.waitForResponse(r => r.url().endsWith('/api/cab') && r.request().postDataJSON()?.action === 'speed'),
      cab.locator('#live-apply-speed').click(),
    ]);
    const { outcome, snapshot } = await response.json();
    expect(outcome).toBe('applied');
    expect(snapshot.state.leases.shunter.owner).toBe('manual');
    expect(snapshot.state.leases.shunter.requested_speed_mm_per_tick).toBeGreaterThan(0);
    await cab.locator('#live-release').click({ timeout: 15_000 });
  }
}

// MS47 can clear and return to Stop between two browser polls. Feed the
// exact recorded states back through each screen without racing the clock.
async function replay(cab, live, manual) {
  await visit(cab, live.origin + '/cab');
  await expect(cab.locator('#scenario-description')).toContainText('Platform loop');
  if (manual) await drive(cab);
  else await cab.locator('#live-start').click();
  await expect(cab.locator('#live-recording')).toBeVisible({ timeout: 35_000 });
  await expect(cab.locator('#session-movements tr[data-state="completed"]')).toHaveCount(8);
  const response = await cab.request.get(live.origin + '/api/replay');
  expect(response.ok()).toBe(true);
  const report = await response.json();
  expect(report.platform_loop).toBe(true);
  const states = report.handover.steps.map(step => step.state);
  const tv = await cab.context().newPage();
  await tv.setViewportSize({ width: 1920, height: 1080 });
  const both = check => Promise.all([cab, tv].map(check));
  const completed = await live.state();
  let frame = completed;
  let revision = completed.revision;
  await cab.context().route('**/api/state', route => route.fulfill({ json: frame }));
  await Promise.all([reload(cab), visit(tv, live.origin + '/tv')]);
  function show(state, changes = {}) {
    frame = { ...completed, revision: ++revision, status: 'running', state,
      operating_session: { ...completed.operating_session, tick: state.railway.tick }, ...changes };
  }
  return { states, show, both };
}

async function checkPlatform(page) {
  await expect(page.locator('#trains [data-train="passenger"] .train-location')).toHaveText('Platform');
  // Independent station centre coordinates from maryport-r13.svg. The
  // passenger body must be beside the platform, clear of both through lines.
  const roads = await page.locator('#diagram').evaluate(canvas => {
    const { width, height } = canvas.getBoundingClientRect();
    const scale = Math.min((width - (width > 550 ? 48 : 20)) / 3340, (height - 32) / 2750);
    return [167.5, 222.5, 277.5].map(y => {
      const py = (height / 2 + (y - 1375) * scale) * canvas.height / height;
      const pixels = canvas.getContext('2d').getImageData(canvas.width / 2 - 2, Math.round(py) - 1, 4, 3).data;
      for (let i = 0; i < pixels.length; i += 4) {
        if (Math.abs(pixels[i] - 131) < 12 && Math.abs(pixels[i + 1] - 198) < 12 && pixels[i + 2] > 243) return true;
      }
      return false;
    });
  });
  expect(roads).toEqual([true, false, false]);
}

async function checkStarter(page, id, aspect) {
  await expect(row(page, id)).toHaveAttribute('data-aspect', aspect);
  const colors = await head(page, id).evaluate(button => {
    const canvas = document.querySelector('#diagram');
    const map = canvas.getBoundingClientRect(), box = button.getBoundingClientRect();
    const sx = canvas.width / map.width, sy = canvas.height / map.height;
    const data = canvas.getContext('2d').getImageData(
      (box.left - map.left) * sx, (box.top - map.top) * sy, box.width * sx, box.height * sy).data;
    const lit = new Set();
    for (let i = 0; i < data.length; i += 4) {
      if (data[i] > 220 && data[i + 1] < 135 && data[i + 2] < 160) lit.add('red');
      if (data[i] < 135 && data[i + 1] > 210 && data[i + 2] < 180) lit.add('green');
    }
    return [...lit];
  });
  expect(colors, id).toEqual(aspect === 'unavailable' ? [] : [aspect]);
}

test('R13 platform loop shows platform turnbacks and MS47 on cab and TV during manual goods',
  async ({ page: cab }) => {
    test.setTimeout(80_000);
    const live = await launchMaryport(settings);
    try {
      const { states, show, both } = await replay(cab, live, true);
      const departures = [], arrivals = [];
      for (let i = 1; i < states.length; i++) {
        const before = states[i - 1], after = states[i];
        const train = passenger(before), next = passenger(after);
        expect(before.leases.passenger.owner).toBe('automation');
        expect(signal(before, 'down-circuit').aspect).toBe('red');
        if (train.active_route && !next.active_route && next.block === 'down-platform') {
          arrivals.push(next.facing);
          show(after);
          await both(async page => {
            await expect(page.locator('#tick')).toHaveText(String(after.railway.tick));
            await checkPlatform(page);
          });
        }
        if (train.block !== 'down-platform' || next.block === train.block) continue;
        const id = train.facing === 'b' ? 'ms47' : 'platform-up';
        departures.push([id, next.block]);
        show(before);
        await both(async page => {
          await checkStarter(page, id, 'green');
          await checkStarter(page, 'down-circuit', 'red');
          await checkPlatform(page);
          if (departures.length === 2) {
            await head(page, id).focus();
            await expect(page.locator('#signal-tip')).toContainText('MS47 · Down platform starter');
            await expect(page.locator('#signal-tip')).toContainText('Platform towards Carlisle · Green · Proceed');
            const view = page === cab ? 'cab' : 'tv';
            const file = new URL(`../../target/displays/r13-platform-loop-ms47-${view}.png`, import.meta.url);
            await page.locator('#layout-map').screenshot({ path: fileURLToPath(file) });
          }
        });
        show(after);
        await both(page => checkStarter(page, id, 'red'));
      }
      const pair = [['platform-up', 'down-platform-south'], ['ms47', 'down-platform-north']];
      expect(departures).toEqual([...pair, ...pair]);
      expect(arrivals).toEqual(['a', 'b', 'a', 'b']);
    } finally {
      await live.close();
    }
  });

test('R13 platform loop rejects stale routes and false departures on cab and TV', async ({ page: cab }) => {
  test.setTimeout(60_000);
  const live = await launchMaryport(settings);
  try {
    const { states, show, both } = await replay(cab, live, false);
    const arrival = states.find(s => signal(s, 'ms14').aspect === 'green');
    show(arrival);
    await both(async page => {
      await expect(row(page, 'ms14')).toHaveAttribute('data-aspect', 'green');
      await head(page, 'ms14').focus();
      await expect(page.locator('#signal-tip')).toContainText('From Carlisle via XO2 and T2 to the platform');
    });
    const departure = states.find(s => signal(s, 'ms47').aspect === 'green');
    const wrongPoints = structuredClone(departure);
    wrongPoints.railway.points.t2 = 'normal';
    const t2 = signal(wrongPoints, 'ms47').points.find(point => point.id === 't2');
    t2.commanded = t2.observed = 'normal';
    const oldRoute = structuredClone(departure);
    signal(oldRoute, 'down-circuit').route = 'passenger-via-down';
    const through = structuredClone(departure);
    signal(through, 'down-circuit').aspect = 'green';
    for (const [state, changes] of [
      [oldRoute], [through], [wrongPoints], [departure, { revision: 0 }], [departure, { platform_loop: false }],
    ]) {
      show(departure);
      await both(async page => {
        await checkStarter(page, 'ms47', 'green');
        await head(page, 'ms47').focus();
        await expect(page.locator('#signal-tip')).toContainText('Green · Proceed');
      });
      show(state, changes);
      await both(async page => {
        await expect(page.locator('#route-signals [data-aspect="unavailable"]')).toHaveCount(13);
        await expect(page.locator('#signal-tip')).toContainText('Unavailable');
        await checkStarter(page, 'ms47', 'unavailable');
      });
    }
  } finally {
    await live.close();
  }
});
