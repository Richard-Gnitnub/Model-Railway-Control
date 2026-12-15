import { fileURLToPath } from 'node:url';
import { expect, test } from '@playwright/test';
import { launchMaryport } from './support.mjs';

const hd = { width: 1920, height: 1080 };
const uhd = { width: 3840, height: 2160 };
const route = ['block:goods-siding', 'block:up-east', 'block:xo3-lead', 'point:xo3-main', 'point:xo3-yard'];
const aspect = '[data-signal="workington-shunt"]';

async function press(page, button, action, outcome = 'applied') {
  const [response] = await Promise.all([
    page.waitForResponse(r => r.url().endsWith('/api/cab') && r.request().postDataJSON()?.action === action),
    page.locator(button).click(),
  ]);
  expect(response.status()).toBe(200);
  const reply = await response.json();
  expect(reply.outcome).toBe(outcome);
  return reply.snapshot;
}

async function geometry(tv) {
  for (const id of ['#diagram', '#authority-title', aspect]) {
    await expect(tv.locator(id)).toBeInViewport({ ratio: 1 });
  }
  return tv.evaluate(signal => ['#diagram', '#train-panel', signal, '#authority-title'].map(id => {
    const { x, y, width, height } = document.querySelector(id).getBoundingClientRect();
    return [x, y, width, height];
  }), aspect);
}

async function capture(tv, name, viewport, stage = 'hold') {
  await expect(tv.locator('#xo3-proof')).toBeInViewport({ ratio: 1 });
  await expect(tv.locator('#locks')).toBeInViewport({ ratio: 1 });
  expect(await tv.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true);
  const path = fileURLToPath(new URL(`../../target/displays/r13-xo3-${stage}-${name}.png`, import.meta.url));
  const png = await tv.screenshot({ path });
  expect([png.readUInt32BE(16), png.readUInt32BE(20)]).toEqual([viewport.width, viewport.height]);
}

function checkHold(snapshot) {
  const { railway, route_signals: signals } = snapshot.state;
  expect(Object.keys(railway.locks).sort()).toEqual(route);
  for (const key of route) {
    expect(railway.locks[key]).toMatchObject({ locomotive: 'shunter', route: 'up-to-siding' });
  }
  expect(railway.locomotives.find(train => train.id === 'shunter')).toMatchObject({
    block: 'up-east', speed_mm_per_tick: 0,
  });
  expect(signals.find(signal => signal.id === 'workington-shunt')).toMatchObject({
    aspect: 'red', holds_movement: true,
  });
}

test('R13 XO3 separates the two end proofs, holds at Danger and releases only after cab acknowledgement',
  async ({ page: tv, context }) => {
    const live = await launchMaryport({ args: ['--maryport-r13', '--signalled-timetable'], tickMs: 100 });
    const cab = await context.newPage();
    const errors = [];
    for (const page of [cab, tv]) page.on('pageerror', error => errors.push(error.message));
    try {
      await tv.setViewportSize(hd);
      await Promise.all([tv.goto(live.origin + '/tv'), cab.goto(live.origin + '/cab')]);
      await expect(tv.locator('#scenario-title')).toHaveText('Maryport R13');
      await expect(tv.locator('#xo3-start')).toBeHidden();
      const before = await geometry(tv);
      await press(cab, '#xo3-start', 'start_xo3_drill');
      await expect(tv.locator('#xo3-status')).toHaveText('Recovery required');
      await expect(tv.locator('#xo3-main-link')).toHaveText('Online');
      await expect(tv.locator('#xo3-yard-link')).toHaveText('Offline');
      for (const end of ['main', 'yard']) await expect(tv.locator('#xo3-' + end + '-command')).toHaveText('Reverse');
      await expect(tv.locator('#xo3-main-observed')).toHaveText('Reverse');
      await expect(tv.locator('#xo3-yard-observed')).toHaveText('Unknown');
      await expect(tv.locator('#xo3-aspect')).toHaveText('Danger');
      await expect(tv.locator(aspect)).toHaveAttribute('data-aspect', 'red');
      await expect(tv.locator('#xo3-locks')).toContainText('5 locks');
      await expect(tv.locator('#activity')).toContainText('Passenger route blocked');
      await expect(tv.locator('#session-movements tr').first()).toContainText('Held at XO3');
      const detail = tv.locator(aspect + ' small');
      expect(await detail.evaluate(el => el.scrollHeight <= el.clientHeight + 1)).toBe(true);
      await expect(cab.locator('#xo3-ack')).toBeDisabled();
      await expect(cab.locator('#xo3-restore')).toBeEnabled();
      await expect(cab.locator('#xo3-restart')).toBeHidden();
      checkHold(await live.state());
      expect(await geometry(tv)).toEqual(before);
      await capture(tv, '1080p', hd);
      await tv.setViewportSize(uhd);
      const held = await geometry(tv);
      await capture(tv, '4k', uhd);

      checkHold(await press(cab, '#xo3-stale', 'test_stale_xo3_feedback', 'unreconciled'));
      await expect(cab.locator('#live-feedback')).toHaveText('Stale XO3 feedback rejected.');
      await expect(cab.locator('#xo3-ack')).toBeDisabled();
      await expect(cab.locator('#xo3-yard-observed')).toHaveText('Unknown');
      checkHold(await press(cab, '#xo3-restore', 'restore_xo3_feedback'));
      await expect(tv.locator('#xo3-status')).toHaveText('Both ends proved');
      await expect(tv.locator('#xo3-yard-link')).toHaveText('Online');
      await expect(tv.locator('#xo3-yard-observed')).toHaveText('Reverse');
      await expect(tv.locator('#xo3-aspect')).toHaveText('Danger');
      await expect(cab.locator('#xo3-ack')).toBeEnabled();
      const proved = await live.state();
      checkHold(proved);
      expect(await geometry(tv)).toEqual(held);

      // A stale browser view must never enable the confirmation button.
      const damaged = structuredClone(proved);
      damaged.revision++;
      damaged.state.xo3.yard.sample_tick--;
      await cab.route('**/api/state', r => r.fulfill({ json: damaged }));
      await expect(cab.locator('#xo3-yard-observed')).toHaveText('Unknown');
      await expect(cab.locator('#xo3-ack')).toBeDisabled();
      await cab.unroute('**/api/state');
      await expect(cab.locator('#xo3-ack')).toBeEnabled();
      await tv.route('**/api/state', r => r.abort());
      await expect(tv.locator('#xo3-status')).toHaveText('Connection lost');
      await expect(tv.locator('#xo3-aspect')).toHaveText('Unavailable');
      await expect(tv.locator('#xo3-main-observed')).toHaveText('Unknown');
      expect(await geometry(tv)).toEqual(held);
      await tv.unroute('**/api/state');
      await expect(tv.locator('#xo3-status')).toHaveText('Both ends proved');
      await tv.setViewportSize(hd);
      expect(await geometry(tv)).toEqual(before);

      await press(cab, '#xo3-ack', 'acknowledge_xo3');
      await expect(tv.locator('#xo3-aspect')).toHaveText('Proceed');
      await expect(tv.locator('#xo3-aspect')).toHaveText('Danger');
      await expect(cab.locator('#live-recording')).toBeVisible({ timeout: 26000 });
      await expect(tv.locator('#xo3-locks')).toContainText('0 locks');
      const done = await live.state();
      expect(done.operating_session.movements).toHaveLength(8);
      expect(done.operating_session.movements.every(move => move.status === 'completed')).toBe(true);
      expect(done.state.railway.locks).toEqual({});
      expect(await geometry(tv)).toEqual(before);
      await cab.locator('#live-reset').click();
      await expect(cab.locator('#xo3-start')).toBeEnabled();
      await expect(tv.locator('#xo3-proof')).toBeHidden();
      expect(errors).toEqual([]);
    } finally {
      await live.close();
    }
  });

test('R13 XO3 restart holds five locks at Danger until fresh proof and cab acknowledgement',
  async ({ page: tv, context }, testInfo) => {
    const live = await launchMaryport({
      args: ['--maryport-r13', '--signalled-timetable', '--session-recovery'],
      checkpoint: testInfo.outputPath('xo3.json'),
      tickMs: 120,
    });
    const cab = await context.newPage();
    const errors = [];
    for (const page of [cab, tv]) page.on('pageerror', error => errors.push(error.message));
    const alert = tv.locator('#session-recovery-alert');
    const ack = cab.locator('#xo3-ack');
    try {
      await tv.setViewportSize(hd);
      await Promise.all([tv.goto(live.origin + '/tv'), cab.goto(live.origin + '/cab')]);
      await press(cab, '#xo3-start', 'start_xo3_drill');
      await expect(cab.locator('#xo3-restart')).toBeEnabled();
      await expect(tv.locator('#xo3-yard-link')).toHaveText('Offline');
      const before = await live.state();
      checkHold(before);
      const map = await geometry(tv);
      const reboot = await press(cab, '#xo3-restart', 'restart_xo3');
      expect(reboot.run_id).not.toBe(before.run_id);
      checkHold(reboot);
      expect(reboot.state.railway.locks).toEqual(before.state.railway.locks);
      expect(reboot.state.recovery_required).toBe(true);
      expect(reboot.session_recovery.hold).toMatchObject({
        reason: 'restart', standstill_verified: false, points_ready: false,
      });
      expect(reboot.state.xo3).toMatchObject({
        phase: 'held', matching_ticks: 0, standstill_verified: false,
        main: { online: true, sample_tick: null, servo: { observed: 'unknown' } },
        yard: { online: false, sample_tick: null, servo: { observed: 'unknown' } },
      });
      await expect(alert).toContainText('Recovery required');
      await expect(tv.locator('#session-recovery-detail')).toContainText('XO3 restart');
      await expect(tv.locator('#detector-status')).toBeHidden();
      await expect(cab.locator('#detector-status')).toBeHidden();
      await expect(tv.locator('#xo3-status')).toHaveText('Yard offline');
      await expect(tv.locator('#xo3-main-observed')).toHaveText('Reverse');
      await expect(tv.locator('#xo3-yard-link')).toHaveText('Offline');
      await expect(tv.locator('#xo3-yard-observed')).toHaveText('Unknown');
      await expect(tv.locator('#xo3-locks')).toContainText('5 locks');
      await expect(tv.locator('#xo3-aspect')).toHaveText('Danger');
      await expect(cab.locator('#xo3-restart')).toBeHidden();
      await expect(cab.locator('#session-recovery-controls')).toBeHidden();
      await expect(cab.locator('#live-apply-speed')).toBeDisabled();
      await expect(ack).toBeDisabled();
      expect(await geometry(tv)).toEqual(map);
      await expect(alert).toBeInViewport({ ratio: 1 });
      await capture(tv, '1080p', hd, 'restart');
      await tv.setViewportSize(uhd);
      await expect(alert).toBeInViewport({ ratio: 1 });
      const map4k = await geometry(tv);
      await capture(tv, '4k', uhd, 'restart');

      // A separate emergency stop still requires its own reset. That reset
      // cannot acknowledge the checkpoint, restore a link or authorise a move.
      checkHold(await press(cab, '#live-emergency-stop', 'emergency_stop'));
      await expect(cab.locator('#xo3-restore')).toBeDisabled();
      await expect(cab.locator('#live-reset-emergency-stop')).toBeEnabled();
      const reset = await press(cab, '#live-reset-emergency-stop', 'reset_emergency_stop');
      checkHold(reset);
      expect(reset.state.recovery_required).toBe(true);
      expect(reset.state.xo3.yard.online).toBe(false);
      checkHold(await press(cab, '#xo3-stale', 'test_stale_xo3_feedback', 'unreconciled'));
      await expect(cab.locator('#xo3-yard-observed')).toHaveText('Unknown');
      await expect(ack).toBeDisabled();
      checkHold(await press(cab, '#xo3-restore', 'restore_xo3_feedback'));
      await expect(tv.locator('#xo3-status')).toHaveText('Both ends proved');
      await expect(tv.locator('#xo3-aspect')).toHaveText('Danger');
      await expect(alert).toBeVisible();
      await expect(ack).toBeEnabled();
      await expect(cab.locator('#live-acknowledge-session-recovery')).toBeDisabled();
      const proved = await live.state();
      checkHold(proved);
      expect(proved.state.xo3.matching_ticks).toBe(4);
      expect(proved.session_recovery.hold).toMatchObject({
        standstill_verified: true, station_ready: true, points_ready: true, detectors_ready: true,
      });
      expect(await geometry(tv)).toEqual(map4k);

      // Fresh contacts alone do not replace the post-restart station poll.
      const incomplete = structuredClone(proved);
      incomplete.revision++;
      incomplete.session_recovery.hold.station_ready = false;
      await cab.route('**/api/state', route => route.fulfill({ json: incomplete }));
      await expect(ack).toBeDisabled();
      await cab.unroute('**/api/state');
      await expect(ack).toBeEnabled();
      // Changing the cause of the hold must not expose a generic release.
      const disconnected = structuredClone(proved);
      disconnected.revision++;
      disconnected.session_recovery.hold.reason = disconnected.state.session_recovery.reason = 'cab_disconnected';
      await cab.route('**/api/state', route => route.fulfill({ json: disconnected }));
      await expect(cab.locator('#session-recovery-detail')).toHaveText('Cab disconnected.');
      await expect(cab.locator('#session-recovery-controls')).toBeHidden();
      await expect(ack).toBeEnabled();
      await cab.unroute('**/api/state');
      await expect(cab.locator('#session-recovery-detail')).toContainText('XO3 restart');
      await tv.setViewportSize(hd);
      const released = await press(cab, '#xo3-ack', 'acknowledge_xo3');
      expect(released.run_id).toBe(reboot.run_id);
      expect(released.state.recovery_required).toBeFalsy();
      expect(released.session_recovery.hold).toBeNull();
      expect(released.state.railway.locks).toEqual(before.state.railway.locks);
      await expect(alert).toBeHidden();
      await expect(cab.locator('#session-recovery-controls')).toBeVisible();
      await expect(tv.locator('#xo3-aspect')).toHaveText('Proceed');
      expect(await geometry(tv)).toEqual(map);
      expect(errors).toEqual([]);
    } finally {
      await live.close();
    }
  });
