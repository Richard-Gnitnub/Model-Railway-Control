import { execFile } from 'node:child_process';
import { createHash } from 'node:crypto';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import { promisify } from 'node:util';
import { expect, test, visit } from './coverage-fixture.mjs';
import { binaryPath, controllerOptions, launchMaryport } from './support.mjs';

const train = (state, id) => state.railway.locomotives.find(loco => loco.id === id);
const tickMs = 550;
const output = name => fileURLToPath(new URL(`../../target/displays/r13-operation-${name}`, import.meta.url));

async function press(cab, button, action, outcome) {
  const [response] = await Promise.all([
    cab.waitForResponse(r => r.url().endsWith('/api/cab') && r.request().postDataJSON()?.action === action),
    cab.locator(button).click(),
  ]);
  expect(response.status()).toBe(200);
  const reply = await response.json();
  expect(reply.outcome).toBe(outcome);
  return reply.snapshot.state;
}

// Inspect the journal at the ownership transitions. A TV poll can miss a tick.
function checkHandover({ scenario, steps }, manual) {
  const transfers = scenario.events.flatMap((event, index) =>
    ['acquire', 'release'].includes(event.type) ? [index] : []);
  expect(transfers.map(i => scenario.events[i].type)).toEqual(manual ? ['acquire', 'release'] : []);
  if (!manual) return;
  const [take, give] = transfers;
  for (const i of transfers) {
    expect(scenario.events[i].locomotive).toBe('shunter');
    expect(train(steps[i].state, 'shunter').speed_mm_per_tick).toBeGreaterThan(0);
    expect(steps[i].state.railway).toEqual(steps[i - 1].state.railway);
    expect(steps[i].commands).toEqual([]);
  }
  for (const { state } of steps.slice(take, give)) {
    expect(state.leases.shunter.owner).toBe('manual');
    expect(state.leases.passenger.owner).toBe('automation');
    const held = Object.keys(state.railway.locks).filter(k => state.railway.locks[k].locomotive === 'shunter');
    expect(held.sort()).toEqual(['block:goods-siding', 'block:headshunt', 'point:xo3-yard']);
  }
  const position = i => {
    const passenger = train(steps[i].state, 'passenger');
    return [passenger.block, passenger.position_mm];
  };
  expect(position(give)).not.toEqual(position(take));
  expect(steps[give].state.leases.shunter.owner).toBe('automation');
  return transfers.map(i => steps[i].state.railway.tick);
}

for (const mode of ['automatic', 'manual']) {
  test(`R13 signalled timetable with ${mode} control during goods withdrawal`, async ({ page: tv, context }) => {
    test.setTimeout(125_000);
    const manual = mode === 'manual';
    const live = await launchMaryport({ args: ['--maryport-r13', '--signalled-timetable'], tickMs });
    try {
      const cab = await context.newPage();
      await tv.setViewportSize({ width: 1920, height: 1080 });
      await Promise.all([visit(cab, live.origin + '/cab'), visit(tv, live.origin + '/tv')]);
      await press(cab, '#live-start', 'start', 'applied');
      await expect.poll(async () => {
        const { state } = await live.state();
        const goods = train(state, 'shunter');
        const passenger = train(state, 'passenger');
        return goods.active_route === 'siding-to-headshunt' && goods.speed_mm_per_tick > 0
          && passenger.active_route === 'passenger-via-up' && passenger.speed_mm_per_tick > 0;
      }, { intervals: [75], timeout: 35_000 }).toBe(true);
      const start = manual ? await press(cab, '#live-acquire', 'acquire', 'acquired') : (await live.state()).state;
      if (manual) {
        const throttle = cab.locator('#live-speed');
        await expect(throttle).toBeEnabled();
        await throttle.evaluate(input => {
          input.valueAsNumber = 63;
          input.dispatchEvent(new Event('input', { bubbles: true }));
        });
        const driven = await press(cab, '#live-apply-speed', 'speed', 'applied');
        expect(driven.leases.shunter.requested_speed_mm_per_tick).toBe(120);
      }
      const elapsed = async () => (await live.state()).state.railway.tick - start.railway.tick;
      await expect.poll(elapsed, { intervals: [75] }).toBeGreaterThanOrEqual(2);
      await Promise.all([
        tv.screenshot({ path: output(`${mode}-1080p.png`) }),
        cab.screenshot({ path: output(`${mode}-cab.png`), fullPage: true }),
      ]);
      if (manual) {
        await expect.poll(elapsed, { intervals: [75] }).toBeGreaterThanOrEqual(6);
        const returned = await press(cab, '#live-release', 'release', 'released');
        expect(train(returned, 'shunter').speed_mm_per_tick).toBe(120);
      }
      await expect(cab.locator('#live-recording')).toBeVisible({ timeout: 90_000 });
      const [download] = await Promise.all([cab.waitForEvent('download'), cab.locator('#live-recording').click()]);
      const path = output(`${mode}.json`);
      await download.saveAs(path);
      const bytes = await readFile(path);
      const { stdout } = await promisify(execFile)(binaryPath, ['replay', path], {
        ...controllerOptions, encoding: 'buffer', maxBuffer: 64 * 1024 * 1024,
      });
      expect(stdout.equals(bytes)).toBe(true);
      const report = JSON.parse(bytes.toString());
      expect(report.maryport_r13).toBe(true);
      const { tick, movements } = report.operating_session;
      expect(movements).toHaveLength(8);
      for (const row of movements) expect(row.status).toBe('completed');
      const transfers = checkHandover(report.handover, manual);
      console.log(JSON.stringify({
        mode, tickMs, tick, transfers, sha256: createHash('sha256').update(bytes).digest('hex'),
        movements: movements.map(m => [m.id, m.departed_tick, m.arrived_tick, m.wait_reason]),
      }));
    } finally {
      await live.close();
    }
  });
}
