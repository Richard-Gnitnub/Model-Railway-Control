import { execFile } from 'node:child_process';
import { readFile, writeFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import { promisify } from 'node:util';
import { expect, test as base, visit, closePage } from './coverage-fixture.mjs';
import { binaryPath, controllerOptions, launchMaryport } from './support.mjs';

const run = promisify(execFile);
const hd = { width: 1920, height: 1080 };
const uhd = { width: 3840, height: 2160 };
const control = (cab, action) => cab.locator(`[data-action="${action}"]`);

const test = base.extend({
  drill: async ({ page: tv, browser }, use) => {
    const live = await launchMaryport({ args: ['--accessory-node-drill'], tickMs: 100 });
    const cab = await browser.newPage({ viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true });
    const errors = [];
    const observe = page => page.on('pageerror', error => errors.push(error.message));
    try {
      observe(tv);
      observe(cab);
      await tv.setViewportSize(hd);
      await Promise.all([visit(tv, live.origin + '/tv'), visit(cab, live.origin + '/cab')]);
      await expect(tv.locator('#status')).toHaveText('Awaiting route');
      await expect(control(cab, 'reserve')).toBeEnabled();
      await expect(tv.locator('[data-action]:visible')).toHaveCount(0);
      await use({ live, tv, cab, observe });
      expect(errors).toEqual([]);
    } finally {
      await closePage(cab);
      await live.close();
    }
  },
});

async function command(cab, action) {
  await expect(control(cab, action)).toBeEnabled();
  const [response] = await Promise.all([
    cab.waitForResponse(r => r.url().endsWith('/api/cab') && r.request().postDataJSON()?.action === action),
    control(cab, action).click(),
  ]);
  expect(response.status()).toBe(200);
  return response.json();
}

async function capture(page, name, size) {
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true);
  const path = fileURLToPath(new URL(`../../target/displays/accessory-${name}.png`, import.meta.url));
  const png = await page.screenshot({ path, fullPage: !size });
  if (size) {
    expect([png.readUInt32BE(16), png.readUInt32BE(20)]).toEqual([size.width, size.height]);
  }
}

async function geometry(tv) {
  for (const id of ['diagram', 'status', 'locks', 'point', 'signal', 'point-normal', 'point-reverse',
    'signal-danger', 'signal-clear']) {
    await expect(tv.locator('#' + id)).toBeInViewport({ ratio: 1 });
  }
  const diagram = await tv.locator('#diagram').boundingBox();
  expect(diagram.width).toBeGreaterThan(tv.viewportSize().width * 0.35);
  return diagram;
}

async function recover({ cab, live, tv }, locks) {
  await expect(tv.locator('#status')).toHaveText('Recovery required');
  await expect(tv.locator('#lock-count')).toHaveText('3 locks');
  await expect(control(cab, 'acknowledge')).toBeDisabled();
  await expect(control(cab, 'move')).toBeDisabled();
  await command(cab, 'restore');
  await expect(control(cab, 'acknowledge')).toBeEnabled();
  expect((await live.state()).state).toMatchObject({
    phase: 'held', recovery_required: true, can_move: false, position: 0, locks,
  });
  await expect(tv.locator('#status')).toHaveText('Recovery required');
  await command(cab, 'acknowledge');
  await expect(tv.locator('#status')).toHaveText('Ready to move');
  await expect(control(cab, 'move')).toBeEnabled();
  expect((await live.state()).state).toMatchObject({ position: 0, locks, can_move: true });
}

test('VA01/02 a jam holds 08317 on the phone and TV, then a fresh proof permits a replayable run',
  async ({ drill }, testInfo) => {
    const { cab, tv, live } = drill;
    const before = await geometry(tv);
    await command(cab, 'jam_point');
    const { state: { locks } } = await command(cab, 'reserve');
    expect(Object.keys(locks).sort()).toEqual(['block:approach', 'block:reverse-hold', 'point:P01']);
    await expect(tv.locator('#status')).toHaveText('Recovery required');
    await expect(tv.locator('#job')).toHaveText('R13 · Up to goods siding');
    await expect(tv.locator('#point-command')).toHaveText('Reverse');
    await expect(tv.locator('#point-observed')).toHaveText('Unknown');
    await expect(tv.locator('#point-servo')).toHaveText('50%');
    for (const contact of ['normal', 'reverse']) {
      await expect(tv.locator('#point-' + contact)).toHaveText('Open');
    }
    await expect(tv.locator('#signal-command')).toHaveText('Danger');
    expect(await geometry(tv)).toEqual(before);
    await capture(tv, 'point-jam-1080p', hd);
    await capture(cab, 'point-jam-phone');
    await recover(drill, locks);
    await expect(tv.locator('#point-observed')).toHaveText('Reverse');
    await expect(tv.locator('#point-reverse')).toHaveText('Made');
    await expect(tv.locator('#signal-observed')).toHaveText('Clear');
    await expect(tv.locator('#signal-clear')).toHaveText('Made');
    expect((await command(cab, 'conflict')).state.locks).toEqual(locks);
    await command(cab, 'move');
    await expect(tv.locator('#status')).toHaveText('Run complete', { timeout: 10_000 });
    await expect(tv.locator('#signal-observed')).toHaveText('Danger');
    await expect(tv.locator('#lock-count')).toHaveText('0 locks');
    const complete = (await live.state()).state;
    expect(complete.locks).toEqual({});
    expect(complete.tail_clear).toBe(true);
    expect(await geometry(tv)).toEqual(before);

    const [download] = await Promise.all([cab.waitForEvent('download'), cab.locator('#recording').click()]);
    const path = testInfo.outputPath('site.json');
    await download.saveAs(path);
    const report = JSON.parse(await readFile(path, 'utf8'));
    const { stdout } = await run(binaryPath, ['replay', path], controllerOptions);
    expect(JSON.parse(stdout)).toEqual(report);
    expect(report.steps).toContainEqual(expect.objectContaining({ action: 'conflict', applied: false }));
    // Read every transition, including movements too brief for the TV polling interval.
    const states = report.steps.map(step => step.state);
    const firstClear = states.findIndex(state => state.signal.commanded === 'clear');
    const firstMotion = states.findIndex(state => state.position > 0);
    expect(firstClear).toBeGreaterThan(0);
    expect(firstMotion).toBeGreaterThan(firstClear);
    expect(states[firstClear].point).toMatchObject({ observed: 'reverse', contacts: [false, true] });
    expect(states[firstMotion - 1].signal).toMatchObject({ observed: 'clear', contacts: [false, true] });
    const reserved = report.steps.findIndex(step => step.action === 'reserve');
    expect(reserved).toBeGreaterThanOrEqual(0);
    for (const state of states.slice(reserved)) {
      if (!state.tail_clear) expect(state.locks).toEqual(locks);
    }
    const jam = report.steps.find(step => step.state.phase === 'held');
    expect(jam.state.locks).toEqual(locks);
    expect(jam.state.point.observed).toBe('unknown');
    jam.state.point.observed = 'reverse';
    const altered = testInfo.outputPath('false-proof.json');
    await writeFile(altered, JSON.stringify(report));
    await expect(run(binaryPath, ['replay', altered], controllerOptions)).rejects.toMatchObject({ code: 1 });
  });

test('VA03/04 the 4K TV separates the last arm position from fresh proof across power and wireless loss',
  async ({ drill, browser }) => {
    const { cab, tv, live, observe } = drill;
    await tv.setViewportSize(uhd);
    const before = await geometry(tv);
    const { state: { locks } } = await command(cab, 'reserve');
    await expect(tv.locator('#status')).toHaveText('Ready to move');
    await expect(tv.locator('#signal-observed')).toHaveText('Clear');
    await expect(control(cab, 'move')).toBeEnabled();
    await capture(tv, 'ready-4k', uhd);
    const power = await command(cab, 'power_loss');
    expect(power.state).toMatchObject({ power: false, can_move: false, locks, position: 0 });
    await expect(tv.locator('#status')).toHaveText('Recovery required');
    await expect(tv.locator('#signal-servo')).toHaveText('100%');
    await expect(tv.locator('#signal-observed')).toHaveText('Unknown');
    await expect(tv.locator('#signal-proof-note')).toContainText('Unverified');
    expect(await geometry(tv)).toEqual(before);
    await capture(tv, 'power-loss-4k', uhd);
    const scaled = await browser.newPage({ viewport: hd, deviceScaleFactor: 2 });
    try {
      observe(scaled);
      await visit(scaled, live.origin + '/tv');
      await expect(scaled.locator('#status')).toHaveText('Recovery required');
      await geometry(scaled);
      await capture(scaled, 'power-loss-4k-scaled', uhd);
    } finally {
      await closePage(scaled);
    }
    await recover(drill, locks);
    for (const fault of ['wifi_loss', 'broken_signal_lead']) {
      await command(cab, fault);
      await expect(tv.locator('#status')).toHaveText('Recovery required');
      if (fault === 'wifi_loss') await expect(tv.locator('#wifi')).toHaveText('Offline');
      await expect(tv.locator('#signal-observed')).toHaveText('Unknown');
      expect(await geometry(tv)).toEqual(before);
      await recover(drill, locks);
    }
  });

test('the cab loses command access offline and the controller rejects stale run IDs and revisions',
  async ({ drill, request }) => {
    const { cab, tv, live } = drill;
    const initial = await live.state();
    const stale = { run_id: initial.run_id, revision: initial.revision, action: 'reserve' };
    const send = data => request.post(live.origin + '/api/cab', { headers: { Origin: live.origin }, data });
    const replacement = await command(cab, 'reset');
    expect(replacement.run_id).not.toBe(initial.run_id);
    expect((await send(stale)).status()).toBe(409);
    expect((await live.state()).state.phase).toBe('idle');
    await command(cab, 'reserve');
    await expect(control(cab, 'move')).toBeEnabled();
    const staleMove = { run_id: replacement.run_id, revision: replacement.revision, action: 'move' };
    expect((await send(staleMove)).status()).toBe(409);
    const sent = [];
    cab.on('request', r => { if (r.method() === 'POST') sent.push(r.url()); });
    await cab.route('**/api/state', route => route.abort());
    await expect(cab.locator('#connection')).toHaveText('Connection lost');
    await expect(control(cab, 'move')).toBeDisabled();
    await control(cab, 'move').evaluate(button => button.click());
    await cab.unroute('**/api/state');
    await expect(control(cab, 'move')).toBeEnabled();
    await expect(tv.locator('#status')).toHaveText('Ready to move');
    expect(sent).toEqual([]);
    expect((await live.state()).state.position).toBe(0);
  });

test('VA02/03/05 every other cab fault shows the affected proof and retains the route on TV',
  async ({ drill }) => {
    const { cab, tv } = drill;
    const initial = await geometry(tv);
    await command(cab, 'jam_signal');
    const { state: { locks } } = await command(cab, 'reserve');
    await expect(tv.locator('#status')).toHaveText('Recovery required');
    await expect(tv.locator('#signal-servo')).toHaveText('50%');
    await expect(tv.locator('#signal-observed')).toHaveText('Unknown');
    await recover(drill, locks);
    for (const [fault, id, value] of [
      ['contradiction', 'point-observed', 'Conflict'],
      ['broken_point_lead', 'point-reverse', 'Unknown'],
      ['node_reset', 'wifi', 'Offline'],
      ['stale_heartbeat', 'heartbeat', 'Stale'],
      ['feeder_loss', 'feeder', 'Off'],
      ['detached_wagon', 'tail', 'Unknown'],
    ]) {
      const result = await command(cab, fault);
      expect(result.state).toMatchObject({ fault, locks, can_move: false, tail_clear: false });
      await expect(tv.locator('#' + id)).toHaveText(value);
      if (fault === 'detached_wagon') await expect(control(cab, 'restore')).toHaveText('Recover wagon');
      expect(await geometry(tv)).toEqual(initial);
      await recover(drill, locks);
    }
  });
