import { execFile } from 'node:child_process';
import { createHash } from 'node:crypto';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import { promisify } from 'node:util';
import { expect, test, visit } from './coverage-fixture.mjs';
import { binaryPath, controllerOptions, launchMaryport } from './support.mjs';

const tickMs = 550;
const shunter = state => state.railway.locomotives.find(train => train.id === 'shunter');
const capture = name => fileURLToPath(new URL(`../../target/displays/r13-full-manual-${name}.png`, import.meta.url));

// Inspect all transitions, including those between browser polls.
function verifyDrives({ scenario, steps }) {
  const events = scenario.events.filter(event => event.locomotive === 'shunter');
  expect(events.filter(event => event.type === 'auto_speed')).toEqual([]);
  expect(events.filter(event => event.type === 'manual_speed').map(event => event.speed_step))
    .toEqual([95, 84, 32, 84]);
  const movingTicks = new Set();
  const concurrentTicks = new Set();
  for (const { state } of steps) {
    expect(state.leases.passenger.owner).toBe('automation');
    const goods = shunter(state);
    if (goods.speed_mm_per_tick === 0) continue;
    expect(state.leases.shunter.owner).toBe('manual');
    expect(goods.active_route).toBeTruthy();
    movingTicks.add(state.railway.tick);
    if (state.railway.locomotives.some(train => train.id === 'passenger' && train.speed_mm_per_tick > 0)) {
      concurrentTicks.add(state.railway.tick);
    }
  }
  expect(concurrentTicks.size).toBeGreaterThan(0);
  return { movingTicks: movingTicks.size, concurrentTicks: concurrentTicks.size };
}

test('R13 local cab calls and drives all four goods moves while the passenger runs automatically',
  async ({ page: tv, context }, testInfo) => {
    test.setTimeout(160_000);
    const live = await launchMaryport({ args: ['--maryport-r13', '--signalled-timetable'], tickMs });
    const cab = await context.newPage();
    const actions = [];
    const order = cab.locator('#manual-goods');
    const take = cab.locator('#live-acquire');
    const release = cab.locator('#live-release');
    const throttle = cab.locator('#live-speed');
    const errors = [];
    for (const page of [cab, tv]) page.on('pageerror', error => errors.push(error.message));

    async function press(button, action, outcome, operation) {
      const [response] = await Promise.all([
        cab.waitForResponse(r => r.url().endsWith('/api/cab') && r.request().postDataJSON()?.action === action),
        button.click(),
      ]);
      expect(response.status()).toBe(200);
      const request = response.request().postDataJSON();
      if (operation) expect(request.operation).toBe(operation);
      const reply = await response.json();
      expect(reply.outcome).toBe(outcome);
      const { state } = reply.snapshot;
      actions.push([state.railway.tick, operation ?? action, request.speed_step].filter(x => x !== undefined));
      return state;
    }

    async function confirm(operation) {
      await expect(order).toHaveAttribute('data-operation', operation, { timeout: 15_000 });
      await expect(order).toBeEnabled();
      await press(order, 'manual_goods', 'applied', operation);
    }

    async function screens(stage) {
      await expect(tv.locator('#session-movements tr')).toHaveCount(8);
      await Promise.all([
        tv.screenshot({ path: capture(`${stage}-1080p`) }),
        cab.screenshot({ path: capture(`${stage}-cab`), fullPage: true }),
      ]);
    }

    async function drive(route, step, speed, stage) {
      await expect(take).toBeEnabled({ timeout: 15_000 });
      await expect(throttle).toBeDisabled();
      const taken = await press(take, 'acquire', 'acquired');
      expect(shunter(taken)).toMatchObject({ active_route: route, speed_mm_per_tick: 0 });
      expect(taken.leases.shunter).toMatchObject({ owner: 'manual', requested_speed_mm_per_tick: 0 });
      await expect(throttle).toBeEnabled();
      await throttle.fill(String(step));
      const driven = await press(cab.locator('#live-apply-speed'), 'speed', 'applied');
      expect(driven.leases.shunter.requested_speed_mm_per_tick).toBe(speed);
      await expect.poll(async () => shunter((await live.state()).state).speed_mm_per_tick,
        { intervals: [100] }).toBe(speed);
      await expect(release).toBeDisabled();
      await expect(order).toBeHidden();
      if (stage === 'withdrawal') await screens(stage);
      await expect(release).toBeEnabled({ timeout: 42_000 });
      const stopped = (await live.state()).state;
      expect(shunter(stopped).speed_mm_per_tick).toBe(0);
      expect(stopped.leases.shunter.requested_speed_mm_per_tick).toBe(0);
      if (stage === 'contact') {
        expect(shunter(stopped)).toMatchObject({ block: 'goods-siding', position_mm: 80 });
        expect(stopped.railway.wagon_pickup).toMatchObject({ stop_mm: 80, coupled: false });
        await expect(throttle).toBeDisabled();
        await screens(stage);
      } else {
        expect(shunter(stopped).active_route).toBeNull();
      }
      const released = await press(release, 'release', 'released');
      expect(released.leases.shunter.owner).toBe('automation');
    }

    try {
      await tv.setViewportSize({ width: 1920, height: 1080 });
      await Promise.all([visit(cab, live.origin + '/cab'), visit(tv, live.origin + '/tv')]);
      await expect(tv.locator('#manual-goods')).toBeHidden();
      await expect(cab.locator('#live-start')).toBeEnabled();
      await expect(order).toHaveText('Start manual goods');
      await confirm('start');
      await expect(cab.locator('#live-start')).toBeHidden();
      await expect(take).toBeDisabled();
      await confirm('face_siding');
      await confirm('set_out');
      await drive('up-to-siding', 95, 180);
      await confirm('uncouple');
      await confirm('face_headshunt');
      await confirm('withdraw');
      await drive('siding-to-headshunt', 84, 160, 'withdrawal');
      await confirm('face_wagon');
      await confirm('collect');
      await drive('shunt-to-siding', 32, 60, 'contact');
      await confirm('couple');
      await confirm('request_return');
      await drive('siding-to-headshunt', 84, 160);

      const recording = cab.locator('#live-recording');
      await expect(recording).toBeVisible({ timeout: 45_000 });
      const [download] = await Promise.all([cab.waitForEvent('download'), recording.click()]);
      const path = testInfo.outputPath('manual-goods.json');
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
      for (const movement of movements) expect(movement.status).toBe('completed');
      expect(actions).toHaveLength(22);
      expect(errors).toEqual([]);
      console.log(JSON.stringify({
        mode: 'manual-goods', tickMs, tick, ...verifyDrives(report.handover),
        commands: actions.length, actions, sha256: createHash('sha256').update(bytes).digest('hex'),
        movements: movements.map(m => [m.id, m.departed_tick, m.arrived_tick, m.wait_reason]),
      }));
    } finally {
      await live.close();
    }
  });
