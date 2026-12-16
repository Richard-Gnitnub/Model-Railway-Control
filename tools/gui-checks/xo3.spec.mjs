import { fileURLToPath } from 'node:url';
import { expect, test, visit } from './coverage-fixture.mjs';
import { launchMaryport } from './support.mjs';

const hd = { width: 1920, height: 1080 };
const uhd = { width: 3840, height: 2160 };
const route = ['block:goods-siding', 'block:up-east', 'block:xo3-lead', 'point:xo3-main', 'point:xo3-yard'];
const aspect = '[data-signal="workington-shunt"]';
const spring = {
  season: 'Spring', date: '2026-03-21', label: '21 Mar · GMT', weather: 'Clear',
  daylight: ['05:38', '06:14', '18:29', '19:05'],
};
const summer = {
  season: 'Summer', date: '2026-06-21', label: '21 Jun · BST', weather: 'Rain',
  daylight: ['03:39', '04:37', '21:55', '22:52'],
};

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

// The timetable starts at 16:30 and advances ten layout minutes per tick.
// Derive the expected clock from the railway, independently of layout_effects.
function clockAt(snapshot) {
  const minutes = 16 * 60 + 30 + snapshot.state.railway.tick * 10;
  return [Math.floor(minutes / 60) % 24, minutes % 60].map(n => String(n).padStart(2, '0')).join(':');
}

async function ribbon(page, profile, clock, stale = false) {
  const panel = page.getByRole('region', { name: 'Maryport weather and daylight' });
  await expect(panel.getByRole('heading', { name: 'Maryport weather' })).toBeVisible();
  await expect(panel.locator('#layout-conditions')).toBeVisible();
  await expect(panel.locator('#layout-clock')).toBeVisible();
  await expect(panel.locator('#season-info')).toBeVisible();
  await expect(panel.locator('#daylight')).toBeVisible();
  await expect(panel.locator('#layout-conditions')).toHaveText(
    'Day · ' + profile.weather + (stale ? ' · Last received' : ''));
  if (stale) await expect(panel.locator('#scene-icon')).toBeHidden();
  else await expect(panel.locator(profile.weather === 'Rain' ? '#scene-icon .rain' : '#scene-icon .sun')).toBeVisible();
  await expect(panel.locator('#layout-clock')).toHaveText(clock ?? /^\d\d:\d\d$/);
  await expect(panel.locator('#season-name')).toHaveText(profile.season);
  await expect(panel.locator('#layout-year')).toHaveText('2026');
  await expect(panel.locator('#season-date')).toHaveAttribute('datetime', profile.date);
  await expect(panel.locator('#season-date')).toHaveText(profile.label);
  await expect(panel.locator('#daylight dt')).toHaveText(['First light', 'Sunrise', 'Sunset', 'Last light']);
  await expect(panel.locator('#daylight time')).toHaveText(profile.daylight);
}

async function bothRibbons(tv, cab, profile, clock) {
  await Promise.all([ribbon(tv, profile, clock), ribbon(cab, profile, clock)]);
  await expect(tv.locator('#layout-weather-field')).toBeHidden();
  await expect(cab.locator('#layout-weather-field')).toBeVisible();
  await expect(cab.locator('#layout-weather')).toHaveValue(profile.weather.toLowerCase());
  await expect(cab.locator('#layout-season')).toHaveValue(profile.season.toLowerCase());
  await expect(cab.locator('#layout-date')).toHaveValue(profile.date);
}

async function geometry(tv) {
  for (const id of ['#layout-environment', '#diagram', '#authority-title', aspect]) {
    await expect(tv.locator(id)).toBeInViewport({ ratio: 1 });
  }
  // A visible container can still clip the time or a daylight label.
  const clipped = await tv.locator('#layout-environment').evaluate(panel => {
    const bounds = panel.getBoundingClientRect();
    const failures = [];
    for (const group of panel.querySelectorAll('.layout-status, .layout-time, #season-info, #daylight div')) {
      const column = group.getBoundingClientRect();
      for (const label of group.querySelectorAll('h2, span, dt, time')) {
        const range = document.createRange();
        range.selectNodeContents(label);
        const text = range.getBoundingClientRect();
        if (!label.checkVisibility({ opacityProperty: true, visibilityProperty: true })
            || !text.width || !text.height || text.left < column.left - 1 || text.right > column.right + 1
            || text.top < bounds.top || text.bottom > bounds.bottom) failures.push(label.textContent);
      }
    }
    for (const id of ['#diagram', '#train-panel']) {
      if (document.querySelector(id).getBoundingClientRect().top < bounds.bottom) failures.push(id);
    }
    return failures;
  });
  expect(clipped).toEqual([]);
  return tv.evaluate(signal => ['#layout-environment', '#diagram', '#train-panel', signal, '#authority-title'].map(id => {
    const { x, y, width, height } = document.querySelector(id).getBoundingClientRect();
    return [x, y, width, height];
  }), aspect);
}

test('R13 quick start shows the same running weather and daylight on cab and TV without extra flags',
  async ({ page: tv, context }) => {
    const live = await launchMaryport({ args: ['--maryport-r13', '--signalled-timetable'] });
    try {
      const cab = await context.newPage();
      await tv.setViewportSize(uhd);
      await Promise.all([visit(tv, live.origin + '/tv'), visit(cab, live.origin + '/cab')]);
      await bothRibbons(tv, cab, spring, '16:30');
      const ready = await geometry(tv);
      await expect(tv.locator('#layout-sound')).toBeHidden();
      await cab.locator('#live-start').click();
      await expect(tv.locator('#layout-clock')).not.toHaveText('16:30');
      await bothRibbons(tv, cab, spring);
      expect(await geometry(tv)).toEqual(ready);
    } finally {
      await live.close();
    }
  });

test('R13 still offers XO3 with explicit layout effects', async ({ page: tv, context }) => {
  const live = await launchMaryport({ args: ['--maryport-r13', '--signalled-timetable', '--layout-effects'] });
  try {
    const cab = await context.newPage();
    await tv.setViewportSize(hd);
    await Promise.all([visit(tv, live.origin + '/tv'), visit(cab, live.origin + '/cab')]);
    await expect(tv.locator('#layout-sound')).toBeVisible();
    await press(cab, '#xo3-start', 'start_xo3_drill');
    await expect(tv.locator('#xo3-main-observed')).toHaveText('Reverse');
    const held = await live.state();
    checkHold(held);
    await bothRibbons(tv, cab, spring, clockAt(held));
  } finally {
    await live.close();
  }
});

async function capture(tv, name, viewport, stage = 'hold') {
  await expect(tv.locator('#xo3-proof')).toBeInViewport({ ratio: 1 });
  await expect(tv.locator('#locks')).toBeInViewport({ ratio: 1 });
  const movements = tv.locator('#session-movements tr');
  await expect(movements).toHaveCount(8);
  await expect(movements.first()).toBeInViewport({ ratio: 1 });
  await expect(movements.last()).toBeInViewport({ ratio: 1 });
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
      await Promise.all([visit(tv, live.origin + '/tv'), visit(cab, live.origin + '/cab')]);
      await expect(tv.locator('#scenario-title')).toHaveText('Maryport R13');
      await expect(tv.locator('#xo3-start')).toBeHidden();
      await bothRibbons(tv, cab, spring, '16:30');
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
      const stopped = await live.state();
      checkHold(stopped);
      await bothRibbons(tv, cab, spring, clockAt(stopped));
      expect(await geometry(tv)).toEqual(before);
      await capture(tv, '1080p', hd);
      await tv.setViewportSize(uhd);
      const held = await geometry(tv);
      await capture(tv, '4k', uhd);

      checkHold(await press(cab, '#xo3-stale', 'test_stale_xo3_feedback', 'unreconciled'));
      await expect(cab.locator('#live-feedback')).toHaveText('Stale XO3 feedback rejected.');
      await expect(cab.locator('#xo3-ack')).toBeDisabled();
      await expect(cab.locator('#xo3-yard-observed')).toHaveText('Unknown');
      await bothRibbons(tv, cab, spring, clockAt(stopped));
      expect(await geometry(tv)).toEqual(held);
      checkHold(await press(cab, '#xo3-restore', 'restore_xo3_feedback'));
      await expect(tv.locator('#xo3-status')).toHaveText('Both ends proved');
      await expect(tv.locator('#xo3-yard-link')).toHaveText('Online');
      await expect(tv.locator('#xo3-yard-observed')).toHaveText('Reverse');
      await expect(tv.locator('#xo3-aspect')).toHaveText('Danger');
      await expect(cab.locator('#xo3-ack')).toBeEnabled();
      const proved = await live.state();
      checkHold(proved);
      await bothRibbons(tv, cab, spring, clockAt(proved));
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
      await ribbon(tv, spring, clockAt(proved), true);
      expect(await geometry(tv)).toEqual(held);
      await tv.unroute('**/api/state');
      await expect(tv.locator('#xo3-status')).toHaveText('Both ends proved');
      await bothRibbons(tv, cab, spring, clockAt(proved));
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
      await bothRibbons(tv, cab, spring, '16:30');
      expect(await geometry(tv)).toEqual(before);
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
      await Promise.all([visit(tv, live.origin + '/tv'), visit(cab, live.origin + '/cab')]);
      await bothRibbons(tv, cab, spring, '16:30');
      const ready = await geometry(tv);
      await cab.locator('#layout-weather').selectOption('rain');
      await expect(tv.locator('#layout-conditions')).toHaveText('Day · Rain');
      await cab.locator('#layout-season').selectOption('summer');
      await bothRibbons(tv, cab, summer, '16:30');
      await press(cab, '#xo3-start', 'start_xo3_drill');
      await expect(cab.locator('#xo3-restart')).toBeEnabled();
      await expect(tv.locator('#xo3-yard-link')).toHaveText('Offline');
      const before = await live.state();
      checkHold(before);
      await bothRibbons(tv, cab, summer, clockAt(before));
      const map = await geometry(tv);
      expect(map).toEqual(ready);
      await expect(tv.locator('#locks')).toBeInViewport({ ratio: 1 });
      const locks = await tv.locator('#locks').boundingBox();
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
      await bothRibbons(tv, cab, summer, clockAt(await live.state()));
      expect(await geometry(tv)).toEqual(map);
      expect(await tv.locator('#locks').boundingBox()).toEqual(locks);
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
      await bothRibbons(tv, cab, summer, clockAt(reset));
      expect(await geometry(tv)).toEqual(map4k);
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
      await bothRibbons(tv, cab, summer, clockAt(proved));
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
      await bothRibbons(tv, cab, summer);
      expect(await geometry(tv)).toEqual(map);
      expect(errors).toEqual([]);
    } finally {
      await live.close();
    }
  });

for (const fault of [
  {
    title: 'R13 XO3 reconnects with a jammed yard drive and keeps five locks until fresh proof and cab acknowledgement',
    stage: 'jam', flag: 'jammed',
    reconnect: { id: '#xo3-jam', label: 'Reconnect with jam', action: 'reconnect_xo3_jammed' },
    remedy: { id: '#xo3-clear-jam', label: 'Clear yard jam', action: 'clear_xo3_jam' },
    servo: { position: 75, observed: 'unknown', contacts: [false, false] },
    status: 'Yard drive jammed', observed: 'Unknown', instruction: '0/4 pairs · Clear yard jam',
  },
  {
    title: 'R13 XO3 holds five locks at Danger for conflicting yard contacts until correction, fresh proof and cab acknowledgement',
    stage: 'conflict', flag: 'contact_conflict',
    reconnect: { id: '#xo3-conflict', label: 'Reconnect with conflict', action: 'reconnect_xo3_conflict' },
    remedy: { id: '#xo3-correct-contacts', label: 'Correct yard contacts', action: 'correct_xo3_contacts' },
    servo: { position: 100, observed: 'conflict', contacts: [true, true] },
    status: 'Yard contact conflict', observed: 'Conflict', instruction: '0/4 · Correct yard contacts',
  },
]) {
  test(fault.title, async ({ page: tv, context }) => {
    const live = await launchMaryport({ args: ['--maryport-r13', '--signalled-timetable'] });
    const cab = await context.newPage();
    const errors = [];
    for (const page of [cab, tv]) page.on('pageerror', error => errors.push(error.message));
    const clear = cab.locator(fault.remedy.id);
    const ack = cab.locator('#xo3-ack');
    try {
      await tv.setViewportSize(hd);
      await Promise.all([visit(tv, live.origin + '/tv'), visit(cab, live.origin + '/cab')]);
      await bothRibbons(tv, cab, spring, '16:30');
      const ready = await geometry(tv);
      await press(cab, '#xo3-start', 'start_xo3_drill');
      await expect(tv.locator('#xo3-yard-link')).toHaveText('Offline');
      await expect(cab.locator(fault.reconnect.id)).toHaveText(fault.reconnect.label);
      await expect(tv.locator(fault.reconnect.id)).toBeHidden();
      await expect(clear).toBeHidden();
      const offline = await live.state();
      checkHold(offline);
      const locks = await tv.locator('#locks').boundingBox();

      checkHold(await press(cab, fault.reconnect.id, fault.reconnect.action));
      await expect(clear).toHaveText(fault.remedy.label);
      await expect(clear).toBeEnabled();
      await expect(ack).toBeDisabled();
      await expect(tv.locator(fault.remedy.id)).toBeHidden();
      const held = await live.state();
      checkHold(held);
      expect(held.state.railway.locks).toEqual(offline.state.railway.locks);
      expect(held.state.xo3).toMatchObject({
        phase: 'checking', matching_ticks: 0, standstill_verified: true,
        main: { online: true, sample_tick: held.state.railway.tick, servo: { observed: 'reverse' } },
        yard: { online: true, [fault.flag]: true, sample_tick: held.state.railway.tick,
          servo: { commanded: 'reverse', ...fault.servo } },
      });
      for (const page of [tv, cab]) {
        await expect(page.locator('#xo3-status')).toHaveText(fault.status);
        await expect(page.locator('#xo3-instruction')).toHaveText(fault.instruction);
        await expect(page.locator('#xo3-yard-link')).toHaveText('Online');
        await expect(page.locator('#xo3-yard-command')).toHaveText('Reverse');
        await expect(page.locator('#xo3-yard-observed')).toHaveText(fault.observed);
        await expect(page.locator('#xo3-main-observed')).toHaveText('Reverse');
        await expect(page.locator('#xo3-locks')).toContainText('08317 · 5 locks');
        await expect(page.locator('#xo3-aspect')).toHaveText('Danger');
      }
      await expect(tv.locator(aspect)).toHaveAttribute('data-aspect', 'red');
      await expect(tv.locator('#session-movements tr').first()).toContainText('Held at XO3');
      await bothRibbons(tv, cab, spring, clockAt(held));
      expect(await geometry(tv)).toEqual(ready);
      expect(await tv.locator('#locks').boundingBox()).toEqual(locks);
      await capture(tv, '1080p', hd, fault.stage);
      await tv.setViewportSize(uhd);
      const held4k = await geometry(tv);
      await capture(tv, '4k', uhd, fault.stage);

      const stale = await press(cab, '#xo3-stale', 'test_stale_xo3_feedback', 'unreconciled');
      checkHold(stale);
      expect(stale.state.xo3).toEqual(held.state.xo3);
      // A stale poll must disable corrective action in the cab.
      const delayed = structuredClone(stale);
      delayed.revision++;
      delayed.state.xo3.yard.sample_tick--;
      await cab.route('**/api/state', r => r.fulfill({ json: delayed }));
      await expect(cab.locator('#xo3-instruction')).toHaveText('Awaiting fresh feedback');
      await expect(cab.locator('#xo3-yard-observed')).toHaveText('Unknown');
      await expect(clear).toBeDisabled();
      await expect(ack).toBeDisabled();
      await cab.unroute('**/api/state');
      await expect(clear).toBeEnabled();

      const checking = await press(cab, fault.remedy.id, fault.remedy.action);
      checkHold(checking);
      expect(checking.state.xo3).toMatchObject({
        phase: 'checking', matching_ticks: 0, main: { sample_tick: null }, yard: { sample_tick: null },
      });
      expect(checking.state.xo3.yard.epoch).toBeGreaterThan(held.state.xo3.yard.epoch);
      await expect(tv.locator('#xo3-status')).toHaveText('Both ends proved');
      await expect(tv.locator('#xo3-yard-observed')).toHaveText('Reverse');
      await expect(tv.locator('#xo3-aspect')).toHaveText('Danger');
      await expect(ack).toBeEnabled();
      for (const page of [tv, cab]) {
        await expect(page.locator('#xo3-instruction')).toHaveText('4/4 pairs · Acknowledge XO3');
      }
      const proved = await live.state();
      checkHold(proved);
      expect(proved.state.xo3.matching_ticks).toBe(4);
      expect(proved.state.railway.tick).toBe(checking.state.railway.tick + 4);
      for (const end of [proved.state.xo3.main, proved.state.xo3.yard]) {
        expect(end.sample_tick).toBe(proved.state.railway.tick);
        expect(end.servo).toMatchObject({ observed: 'reverse', contacts: [false, true] });
      }
      expect(await geometry(tv)).toEqual(held4k);

      // Challenge the cab independently of the controller's acceptance checks.
      const yard = proved.state.xo3.yard;
      for (const damage of [
        { matching_ticks: 3 },
        { yard: { ...yard, [fault.flag]: true } },
        // The reported indication still says Reverse, but the contacts disagree.
        { yard: { ...yard, servo: { ...yard.servo, contacts: fault.servo.contacts } } },
      ]) {
        const damaged = structuredClone(proved);
        damaged.revision++;
        Object.assign(damaged.state.xo3, damage);
        await cab.route('**/api/state', r => r.fulfill({ json: damaged }));
        await expect(ack).toBeDisabled();
        if (damage.yard) await expect(cab.locator('#xo3-yard-observed')).toHaveText('Unknown');
        await cab.unroute('**/api/state');
        await expect(ack).toBeEnabled();
      }
      const released = await press(cab, '#xo3-ack', 'acknowledge_xo3');
      expect(released.state.xo3.phase).toBe('released');
      expect(released.state.railway.locks).toEqual(offline.state.railway.locks);
      await expect(tv.locator('#xo3-aspect')).toHaveText('Proceed');
      await expect.poll(async () => (await live.state()).state.railway.occupancy['goods-siding'],
        { timeout: 15000 }).toBe('shunter');
      expect(errors).toEqual([]);
    } finally {
      await live.close();
    }
  });
}

test('R13 XO3 loses proof after Proceed and stops short under five locks until four new pairs and cab acknowledgement',
  async ({ page: tv, context }) => {
    const live = await launchMaryport({ args: ['--maryport-r13', '--signalled-timetable'] });
    const cab = await context.newPage();
    const errors = [];
    for (const page of [cab, tv]) page.on('pageerror', error => errors.push(error.message));
    const arm = cab.locator('#xo3-ack-loss');
    const ack = cab.locator('#xo3-ack');
    const shunter = snapshot => snapshot.state.railway.locomotives.find(train => train.id === 'shunter');
    try {
      await tv.setViewportSize(hd);
      await Promise.all([visit(tv, live.origin + '/tv'), visit(cab, live.origin + '/cab')]);
      await bothRibbons(tv, cab, spring, '16:30');
      const ready = await geometry(tv);
      await press(cab, '#xo3-start', 'start_xo3_drill');
      await expect(cab.locator('#xo3-restore')).toBeEnabled();
      await expect(arm).toBeHidden();
      const initial = await press(cab, '#xo3-restore', 'restore_xo3_feedback');
      checkHold(initial);
      await expect(arm).toHaveText('Acknowledge + lose proof');
      await expect(arm).toBeEnabled();
      await expect(cab.locator('#xo3-ack-restart')).toBeHidden();
      await expect(tv.locator('#xo3-ack-loss')).toBeHidden();
      const before = await live.state();
      checkHold(before);
      const delayed = structuredClone(before);
      delayed.revision++;
      delayed.state.xo3.yard.sample_tick--;
      await cab.route('**/api/state', r => r.fulfill({ json: delayed }));
      await expect(arm).toBeDisabled();
      await cab.unroute('**/api/state');
      await expect(arm).toBeEnabled();

      const armed = await press(cab, '#xo3-ack-loss', 'acknowledge_xo3_with_loss');
      expect(armed.state.xo3).toMatchObject({ phase: 'released', approach_loss: 'armed' });
      expect(armed.state.railway.locks).toEqual(initial.state.railway.locks);
      await expect(tv.locator('#xo3-status')).toHaveText('Approaching XO3');
      await expect(tv.locator('#xo3-aspect')).toHaveText('Proceed');
      await expect(tv.locator(aspect)).toHaveAttribute('data-aspect', 'green');
      // Read the brief braking indication, aspect and point feedback in the same frame.
      await expect.poll(() => tv.evaluate(() => ({
        proof: document.querySelector('#xo3-status').textContent,
        aspect: document.querySelector('#xo3-aspect').textContent,
        yard: document.querySelector('#xo3-yard-observed').textContent,
        locks: document.querySelector('#xo3-locks').textContent,
        movement: document.querySelector('#session-movements tr td:last-child').textContent,
      })), { intervals: [100], timeout: 12000 }).toEqual({
        proof: 'Proof lost · braking', aspect: 'Danger', yard: 'Unknown', locks: '08317 · 5 locks',
        movement: expect.stringContaining('Braking'),
      });

      for (const page of [tv, cab]) {
        await expect(page.locator('#xo3-status')).toHaveText('Stopped short of XO3');
        await expect(page.locator('#xo3-instruction')).toHaveText('0/4 · Restore yard Wi-Fi');
        await expect(page.locator('#xo3-main-observed')).toHaveText('Reverse');
        await expect(page.locator('#xo3-yard-link')).toHaveText('Offline');
        await expect(page.locator('#xo3-yard-command')).toHaveText('Reverse');
        await expect(page.locator('#xo3-yard-observed')).toHaveText('Unknown');
        await expect(page.locator('#xo3-aspect')).toHaveText('Danger');
        await expect(page.locator('#xo3-locks')).toHaveText('08317 · 5 locks');
      }
      await expect(tv.locator(aspect)).toHaveAttribute('data-aspect', 'red');
      await expect(tv.locator(aspect)).toContainText('Stopped under lock');
      await expect(tv.locator('#session-movements tr').first()).toContainText('Held at XO3');
      for (const id of ['#xo3-jam', '#xo3-conflict', '#xo3-ack-loss']) await expect(cab.locator(id)).toBeHidden();
      await expect(ack).toBeDisabled();
      const stopped = await live.state();
      checkHold(stopped);
      expect(stopped.state.xo3).toMatchObject({
        phase: 'held', approach_loss: 'tripped', matching_ticks: 0, standstill_verified: true,
        yard: { online: false, sample_tick: null },
      });
      expect(stopped.state.railway.locks).toEqual(initial.state.railway.locks);
      expect(shunter(stopped).position_mm).toBeGreaterThan(shunter(initial).position_mm);
      const margin = 3486 - shunter(stopped).position_mm; // R13 Up East boundary
      expect(margin).toBeGreaterThan(0);
      await expect(tv.locator('#activity')).toContainText(`Stopped ${margin} mm short. Passenger route blocked.`);
      expect(stopped.state.railway.occupancy['xo3-lead']).toBeNull();
      await expect(tv.locator('#layout-clock')).toHaveText(clockAt(stopped));
      expect(await geometry(tv)).toEqual(ready);
      await capture(tv, '1080p', hd, 'loss');
      await tv.setViewportSize(uhd);
      const held4k = await geometry(tv);
      await capture(tv, '4k', uhd, 'loss');

      const stale = await press(cab, '#xo3-stale', 'test_stale_xo3_feedback', 'unreconciled');
      checkHold(stale);
      expect(stale.state.xo3).toEqual(stopped.state.xo3);
      const checking = await press(cab, '#xo3-restore', 'restore_xo3_feedback');
      checkHold(checking);
      expect(checking.state.xo3).toMatchObject({
        phase: 'checking', matching_ticks: 0, main: { sample_tick: null }, yard: { sample_tick: null },
      });
      expect(checking.state.xo3.yard.epoch).toBeGreaterThan(armed.state.xo3.yard.epoch);
      await expect(tv.locator('#xo3-instruction')).toHaveText('4/4 · Acknowledge again');
      await expect(tv.locator('#xo3-aspect')).toHaveText('Danger');
      await expect(arm).toBeHidden();
      await expect(ack).toBeEnabled();
      const proved = await live.state();
      checkHold(proved);
      expect(shunter(proved).position_mm).toBe(shunter(stopped).position_mm);
      expect(proved.state.railway.tick).toBe(checking.state.railway.tick + 4);
      expect(proved.state.xo3.matching_ticks).toBe(4);
      for (const end of [proved.state.xo3.main, proved.state.xo3.yard]) {
        expect(end.sample_tick).toBe(proved.state.railway.tick);
        expect(end.servo).toMatchObject({ observed: 'reverse', contacts: [false, true] });
      }
      expect(await geometry(tv)).toEqual(held4k);
      const resumed = await press(cab, '#xo3-ack', 'acknowledge_xo3');
      expect(resumed.state.railway.locks).toEqual(initial.state.railway.locks);
      await expect(tv.locator('#xo3-aspect')).toHaveText('Proceed');
      await expect.poll(async () => (await live.state()).state.railway.occupancy['xo3-lead'],
        { timeout: 12000 }).toBe('shunter');
      expect(errors).toEqual([]);
    } finally {
      await live.close();
    }
  });

test('R13 XO3 restarts during braking and holds at Danger for fresh proof and a new cab acknowledgement',
  async ({ page: tv, context }, testInfo) => {
    const live = await launchMaryport({
      args: ['--maryport-r13', '--signalled-timetable', '--session-recovery'],
      checkpoint: testInfo.outputPath('braking-restart.json'),
    });
    const cab = await context.newPage();
    const errors = [];
    for (const page of [cab, tv]) page.on('pageerror', error => errors.push(error.message));
    const arm = cab.locator('#xo3-ack-restart');
    const ack = cab.locator('#xo3-ack');
    const alert = tv.locator('#session-recovery-alert');
    try {
      await tv.setViewportSize(hd);
      await Promise.all([visit(tv, live.origin + '/tv'), visit(cab, live.origin + '/cab')]);
      await cab.locator('#layout-weather').selectOption('rain');
      await expect(tv.locator('#layout-conditions')).toHaveText('Day · Rain');
      await cab.locator('#layout-season').selectOption('summer');
      await bothRibbons(tv, cab, summer, '16:30');
      const ready = await geometry(tv);
      await tv.setViewportSize(uhd);
      const ready4k = await geometry(tv);
      await tv.setViewportSize(hd);

      await press(cab, '#xo3-start', 'start_xo3_drill');
      await expect(cab.locator('#xo3-restart')).toBeEnabled();
      await expect(arm).toBeHidden();
      const initial = await press(cab, '#xo3-restore', 'restore_xo3_feedback');
      await expect(arm).toHaveText('Acknowledge + restart while braking');
      await expect(arm).toBeEnabled();
      await expect(tv.locator('#xo3-ack-restart')).toBeHidden();
      const delayed = await live.state();
      delayed.revision++;
      delayed.state.xo3.main.sample_tick--;
      await cab.route('**/api/state', r => r.fulfill({ json: delayed }));
      await expect(arm).toBeDisabled();
      await cab.unroute('**/api/state');
      await expect(arm).toBeEnabled();
      const armed = await press(cab, '#xo3-ack-restart', 'acknowledge_xo3_with_restart');
      expect(armed.state.xo3).toMatchObject({ phase: 'released', approach_loss: 'armed' });
      await expect(tv.locator('#xo3-aspect')).toHaveText('Proceed');
      // Observe the new controller before standstill, in a single TV frame.
      await expect.poll(() => tv.evaluate(() => ({
        alert: document.querySelector('#session-recovery-alert').checkVisibility(),
        detail: document.querySelector('#session-recovery-detail').textContent,
        aspect: document.querySelector('#xo3-aspect').textContent,
        yard: document.querySelector('#xo3-yard-observed').textContent,
        locks: document.querySelector('#xo3-locks').textContent,
      })), { intervals: [100], timeout: 12000 }).toEqual({
        alert: true, detail: 'XO3 restart · 08317 braking.', aspect: 'Danger', yard: 'Unknown', locks: '08317 · 5 locks',
      });
      for (const page of [tv, cab]) {
        await expect(page.locator('#session-recovery-alert strong')).toHaveText('Recovery required');
        await expect(page.locator('#session-recovery-alert')).toBeVisible();
        await expect(page.locator('#session-recovery-detail')).toHaveText('XO3 restart · 946 mm short. Passenger held.');
        await expect(page.locator('#xo3-yard-observed')).toHaveText('Unknown');
        await expect(page.locator('#xo3-instruction')).toHaveText('0/4 · Restore yard Wi-Fi');
        await expect(page.locator('#xo3-aspect')).toHaveText('Danger');
      }
      await expect(tv.locator(aspect)).toHaveAttribute('data-aspect', 'red');
      await expect(arm).toBeHidden();
      await expect(ack).toBeDisabled();
      await expect(cab.locator('#session-recovery-controls')).toBeHidden();
      await expect(cab.locator('#live-apply-speed')).toBeDisabled();
      const stopped = await live.state();
      checkHold(stopped);
      expect(stopped.run_id).toBeGreaterThan(armed.run_id);
      expect(stopped.state.railway.locks).toEqual(initial.state.railway.locks);
      expect(stopped.state.railway.occupancy['xo3-lead']).toBeNull();
      expect(stopped.state.xo3).toMatchObject({
        phase: 'held', approach_loss: 'tripped', matching_ticks: 0, standstill_verified: true,
        yard: { online: false, sample_tick: null },
      });
      // Twelve ticks to loss, one to restart and two more to standstill.
      const restartTick = armed.state.railway.tick + 13;
      expect(stopped.session_recovery.hold).toMatchObject({ reason: 'restart', started_tick: restartTick });
      expect(stopped.state.railway.tick).toBe(restartTick + 2);
      await bothRibbons(tv, cab, summer, clockAt(stopped));
      expect(await geometry(tv)).toEqual(ready);
      await expect(alert).toBeInViewport({ ratio: 1 });
      await capture(tv, '1080p', hd, 'braking-restart');
      await tv.setViewportSize(uhd);
      expect(await geometry(tv)).toEqual(ready4k);
      await expect(alert).toBeInViewport({ ratio: 1 });
      await capture(tv, '4k', uhd, 'braking-restart');

      const stale = await press(cab, '#xo3-stale', 'test_stale_xo3_feedback', 'unreconciled');
      expect(stale.state.xo3).toEqual(stopped.state.xo3);
      const checking = await press(cab, '#xo3-restore', 'restore_xo3_feedback');
      expect(checking.state.xo3.matching_ticks).toBe(0);
      expect(checking.state.xo3.yard.epoch).toBeGreaterThan(armed.state.xo3.yard.epoch);
      await expect(ack).toBeEnabled();
      const proved = await live.state();
      checkHold(proved);
      expect(proved.session_recovery.hold).toMatchObject({
        standstill_verified: true, station_ready: true, points_ready: true, detectors_ready: true,
      });
      expect(proved.state.railway.tick).toBe(stopped.state.railway.tick + 4);
      for (const page of [tv, cab]) {
        await expect(page.locator('#xo3-instruction')).toHaveText('4/4 · Acknowledge again');
        await expect(page.locator('#session-recovery-alert')).toBeVisible();
        await expect(page.locator('#xo3-aspect')).toHaveText('Danger');
      }
      await expect(arm).toBeHidden();
      await bothRibbons(tv, cab, summer, clockAt(proved));
      expect(await geometry(tv)).toEqual(ready4k);
      // Even four current pairs cannot compensate for missing occupancy evidence.
      const incomplete = structuredClone(proved);
      incomplete.revision++;
      incomplete.session_recovery.hold.detectors_ready = false;
      await cab.route('**/api/state', r => r.fulfill({ json: incomplete }));
      await expect(ack).toBeDisabled();
      await cab.unroute('**/api/state');
      await expect(ack).toBeEnabled();
      const released = await press(cab, '#xo3-ack', 'acknowledge_xo3');
      expect(released.run_id).toBe(stopped.run_id);
      expect(released.session_recovery.hold).toBeNull();
      expect(released.state.railway.locks).toEqual(initial.state.railway.locks);
      await expect(alert).toBeHidden();
      await expect(tv.locator('#xo3-aspect')).toHaveText('Proceed');
      expect(errors).toEqual([]);
    } finally {
      await live.close();
    }
  });
