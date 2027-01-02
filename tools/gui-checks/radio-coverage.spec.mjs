import { expect, test, visit } from './coverage-fixture.mjs';
import { launchMaryport } from './support.mjs';

// Watch Web Audio's actual output nodes. Leave synthesis, scheduling, decoding
// and the controller's independent capability and protection checks intact.
async function observeOutput(page) {
  await page.addInitScript(() => {
    const output = window.audioOutput = { ambience: [], tones: [] };
    for (const [kind, sources] of [[AudioBufferSourceNode, output.ambience], [OscillatorNode, output.tones]]) {
      const start = kind.prototype.start;
      kind.prototype.start = function (...args) {
        if (this.loop || this.frequency) {
          const note = { hz: this.frequency?.value, ended: false };
          if (this.loop) note.audible = this.buffer.getChannelData(0).some(sample => Math.abs(sample) > 0.01);
          sources.push(note);
          this.addEventListener('ended', () => { note.ended = true; });
        }
        return start.apply(this, args);
      };
    }
  });
}

async function controls(page, selector, action, outcome = 'applied') {
  const [response] = await Promise.all([
    page.waitForResponse(r => r.url().endsWith('/api/cab') && r.request().postDataJSON()?.action === action),
    page.locator(selector).click(),
  ]);
  expect(response.status()).toBe(200);
  const result = await response.json();
  expect(result.outcome).toBe(outcome);
  return result.snapshot;
}

test('Weather sound follows the scene and falls silent on mute or connection loss', async ({ page: tv, context }) => {
  const live = await launchMaryport({ args: ['--layout-effects'] });
  try {
    const cab = await context.newPage();
    await tv.setViewportSize({ width: 1920, height: 1080 });
    await observeOutput(tv);
    await Promise.all([visit(tv, live.origin + '/tv'), visit(cab, live.origin + '/cab')]);
    const sound = tv.locator('#layout-sound');
    const scene = tv.locator('#layout-effects');
    const weather = cab.locator('#layout-weather');
    const sounds = () => tv.evaluate(() => window.audioOutput.ambience.map(n => n.ended ? 'ended' : n.audible ? 'on' : 'empty'));
    await expect(sound).toHaveAttribute('aria-pressed', 'false');
    await weather.selectOption('rain');
    await expect(tv.locator('#layout-conditions')).toContainText('Rain');
    expect(await sounds()).toEqual([]);
    await sound.click();
    await expect.poll(sounds).toEqual(['on']);
    await weather.selectOption('fog');
    await expect.poll(sounds).toEqual(['ended', 'on']);
    await weather.selectOption('clear');
    await expect.poll(sounds).toEqual(['ended', 'ended']);
    await weather.selectOption('rain');
    await expect.poll(sounds).toEqual(['ended', 'ended', 'on']);

    await sound.click();
    await expect.poll(sounds).toEqual(['ended', 'ended', 'ended']);
    await expect(scene).toHaveAttribute('aria-pressed', 'true');
    await sound.click();
    await expect(sound).toHaveAttribute('aria-pressed', 'true');
    await scene.click();
    await expect(sound).toBeDisabled();
    await expect(tv.locator('#scene-icon')).toHaveAttribute('data-muted', '');
    await expect.poll(sounds).toEqual(['ended', 'ended', 'ended', 'ended']);
    await scene.click();
    await expect(sound).toHaveAttribute('aria-pressed', 'false');
    await sound.click();
    await expect.poll(sounds).toEqual(['ended', 'ended', 'ended', 'ended', 'on']);
    await tv.route('**/api/state', route => route.fulfill({ status: 503 }));
    await expect(tv.locator('#layout-conditions')).toContainText('Last received');
    await expect(sound).toBeDisabled();
    await expect.poll(sounds).toEqual(Array(5).fill('ended'));
    await tv.unroute('**/api/state');
    await expect(sound).toBeEnabled();
    await expect(sound).toHaveAttribute('aria-pressed', 'false');
    expect(await sounds()).toEqual(Array(5).fill('ended'));
    expect((await live.state()).state.railway.tick).toBe(0);
  } finally {
    await live.close();
  }
});

test('Unavailable sound leaves the live display usable and permits a retry', async ({ page: tv, context }) => {
  const live = await launchMaryport({ args: ['--layout-effects', '--locomotive-cab', 'class-37'] });
  try {
    const cab = await context.newPage();
    // Reject the first audio request, as when browser playback permission is denied.
    await context.addInitScript(() => {
      const resume = AudioContext.prototype.resume;
      AudioContext.prototype.resume = function () {
        AudioContext.prototype.resume = resume;
        return Promise.reject(new DOMException('Playback blocked', 'NotAllowedError'));
      };
    });
    await Promise.all([visit(tv, live.origin + '/tv'), visit(cab, live.origin + '/cab')]);
    const sound = tv.locator('#layout-sound');
    const desk = cab.locator('#desk-audio');
    await sound.click();
    await expect(sound).toContainText('Sound unavailable');
    await desk.click();
    await expect(cab.locator('#live-feedback')).toHaveText('Cab sound unavailable in this browser.');
    for (const control of [sound, desk]) await expect(control).toHaveAttribute('aria-pressed', 'false');
    await cab.locator('#layout-weather').selectOption('rain');
    await expect(tv.locator('#layout-conditions')).toContainText('Rain');
    for (const control of [sound, desk]) {
      await control.click();
      await expect(control).toHaveAttribute('aria-pressed', 'true');
    }
    await expect(sound).toContainText('Layout sound');
    expect((await live.state()).state.railway.tick).toBe(0);
  } finally {
    await live.close();
  }
});

test('A late audio permission cannot override mute or resurrect stale cab feedback', async ({ page: cab }) => {
  const live = await launchMaryport({ args: ['--layout-effects', '--locomotive-cab', 'class-37'] });
  try {
    // Model a pending browser audio prompt while the operator mutes the scene.
    await observeOutput(cab);
    await cab.addInitScript(() => {
      const resume = AudioContext.prototype.resume;
      AudioContext.prototype.resume = async function () {
        AudioContext.prototype.resume = resume;
        await resume.call(this);
        await new Promise(resolve => { window.grantPlayback = resolve; });
      };
    });
    await visit(cab, live.origin + '/cab');
    await cab.locator('#layout-weather').selectOption('rain');
    await expect(cab.locator('#layout-conditions')).toContainText('Rain');
    const sound = cab.locator('#layout-sound');
    const scene = cab.locator('#layout-effects');
    await sound.click();
    await cab.waitForFunction(() => Boolean(window.grantPlayback));
    await expect(sound).toBeDisabled();
    await scene.click();
    await cab.evaluate(() => window.grantPlayback());
    await cab.waitForResponse('**/api/state');
    await expect(sound).toHaveAttribute('aria-pressed', 'false');
    expect(await cab.evaluate(() => window.audioOutput.ambience)).toEqual([]);
    await scene.click();
    await sound.click();
    await expect(sound).toHaveAttribute('aria-pressed', 'true');
    expect(await cab.evaluate(() => window.audioOutput.ambience[0].audible)).toBe(true);

    // Drop a cab request and subsequent polls. Never retry the start command.
    let attempts = 0;
    await cab.route('**/api/state', route => attempts ? route.abort() : route.continue());
    await cab.route('**/api/cab', route => {
      attempts++;
      return route.abort();
    });
    await cab.locator('#live-start').click();
    await expect(cab.locator('#desk-state')).toHaveText('Cab feedback unavailable');
    await expect(cab.locator('#desk-aws')).toHaveText('AWS unavailable');
    await expect(cab.locator('#desk-speed')).toHaveText('–');
    await expect(cab.locator('#desk-limit')).toHaveText('–');
    await expect(cab.locator('#live-start')).toBeDisabled();
    await expect.poll(() => cab.evaluate(() => window.audioOutput.ambience[0].ended)).toBe(true);
    await cab.unroute('**/api/state');
    await expect(cab.locator('#live-start')).toBeEnabled();
    await expect(sound).toHaveAttribute('aria-pressed', 'false');
    expect(attempts).toBe(1);
    expect((await live.state()).status).toBe('ready');
  } finally {
    await live.close();
  }
});

function passengerLocks(snapshot) {
  return Object.fromEntries(Object.entries(snapshot.state.railway.locks).filter(([, lock]) => lock.locomotive === 'passenger'));
}

test('The Class 37 horn and AWS warning follow the cab while protection holds the train', async ({ page: cab, context }) => {
  const live = await launchMaryport({ args: ['--locomotive-cab', 'class-37'], tickMs: 350 });
  try {
    const tv = await context.newPage();
    await cab.setViewportSize({ width: 360, height: 800 });
    await tv.setViewportSize({ width: 1920, height: 1080 });
    await observeOutput(cab);
    await Promise.all([visit(cab, live.origin + '/cab'), visit(tv, live.origin + '/tv')]);
    const tones = () => cab.evaluate(() => window.audioOutput.tones);
    const audio = cab.locator('#desk-audio');
    const warning = cab.locator('#desk-aws');
    const acknowledge = cab.locator('#desk-aws-acknowledge');
    await audio.click();
    await expect(audio).toHaveAttribute('aria-pressed', 'true');
    await controls(cab, '#live-start-aws-drill', 'start_aws_drill');
    await controls(cab, '#live-acquire', 'acquire', 'acquired');
    await cab.locator('#desk-power').fill('65');
    await controls(cab, '#desk-apply', 'cab_drive');
    await controls(cab, '#desk-horn', 'cab_horn');
    await expect(tv.locator('#cab-tv-horn')).toHaveText('Horn ×1');
    expect((await tones()).map(n => n.hz)).toEqual(expect.arrayContaining([312, 401]));
    await expect(warning).toHaveText(/AWS warning · [1-3] ticks left/, { timeout: 20_000 });
    await expect(warning).toHaveText('AWS brake applied');
    await expect(tv.locator('#cab-tv-aws')).toHaveText('AWS brake applied');
    await expect(cab.locator('#desk-speed')).toHaveText('0', { timeout: 10_000 });
    await expect(cab.locator('#live-release')).toBeDisabled();
    await expect(acknowledge).toBeDisabled();
    const held = await live.state();
    const locks = passengerLocks(held);
    expect(Object.keys(locks).length).toBeGreaterThan(0);
    expect(held.state.railway.occupancy['up-ne-liftout']).toBeNull();
    expect((await tones()).filter(n => n.hz === 595)).toEqual([{ hz: 595, ended: false }]);

    await controls(cab, '#desk-service-stop', 'cab_drive');
    await expect(tv.locator('#cab-tv-brakes')).toHaveText('100% / 0%');
    await expect(tv.locator('#cab-tv-power')).toHaveText('0%');
    const recovered = await controls(cab, '#desk-aws-acknowledge', 'cab_aws_acknowledge');
    await expect(warning).toHaveText('AWS acknowledged');
    await expect(tv.locator('#cab-tv-aws')).toHaveText('AWS acknowledged');
    await expect.poll(async () => (await tones()).every(n => n.ended)).toBe(true);
    expect(passengerLocks(recovered)).toEqual(locks);
    await audio.click();
    await controls(cab, '#desk-horn', 'cab_horn');
    await expect(tv.locator('#cab-tv-horn')).toHaveText('Horn ×2');
    expect(await tones()).toHaveLength(3);
    await expect(cab.locator('#desk-speed')).toHaveText('0');
  } finally {
    await live.close();
  }
});

test('The freight desk retains a stopped route when reverse power is refused', async ({ page: cab, context }) => {
  const live = await launchMaryport({ args: ['--locomotive-cab', 'distributed-freight'], tickMs: 300 });
  try {
    const tv = await context.newPage();
    await tv.setViewportSize({ width: 1920, height: 1080 });
    await Promise.all([visit(cab, live.origin + '/cab'), visit(tv, live.origin + '/tv')]);
    await controls(cab, '#live-start', 'start');
    await controls(cab, '#live-acquire', 'acquire', 'acquired');
    const reverser = cab.locator('#desk-reverser');
    await expect(reverser).toBeDisabled();
    await cab.locator('#desk-power').fill('68');
    await cab.locator('#desk-remote-power').fill('70');
    await controls(cab, '#desk-apply', 'cab_drive');
    await expect(tv.locator('#cab-tv-remote')).toHaveText('70% / 0%');
    await expect(tv.locator('#cab-tv-force')).toContainText('kN');
    await expect(cab.locator('#desk-force')).toContainText('Rail effort');
    await controls(cab, '#desk-service-stop', 'cab_drive');
    await expect(reverser).toBeEnabled({ timeout: 10_000 });
    await expect(tv.locator('#cab-tv-remote')).toHaveText('0% / 0%');
    const held = passengerLocks(await live.state());
    expect(Object.keys(held).length).toBeGreaterThan(0);
    await reverser.selectOption('reverse');
    await expect(tv.locator('#cab-tv-reverser')).toHaveText('Reverse');
    await cab.locator('#desk-train-brake').fill('0');
    await cab.locator('#desk-power').fill('50');
    const refused = await controls(cab, '#desk-apply', 'cab_drive', 'direction_denied');
    expect(refused.locomotive_cab.drive).toMatchObject({ power: 0, train_brake: 100 });
    expect(passengerLocks(refused)).toEqual(held);
    await expect(tv.locator('#cab-tv-speed')).toHaveText(/^0 \/ /);
    await tv.route('**/api/state', route => route.abort());
    await expect(tv.locator('#cab-tv-title')).toContainText('Cab feedback unavailable');
    await expect(tv.locator('#cab-tv-readings')).toBeHidden();
    await tv.unroute('**/api/state');
    await expect(tv.locator('#cab-tv-reverser')).toHaveText('Reverse');
    await expect(tv.locator('#cab-tv-brakes')).toHaveText('100% / 0%');
  } finally {
    await live.close();
  }
});

test('The cab can repeat an emergency stop before the first reply arrives', async ({ page: cab }) => {
  const live = await launchMaryport({ args: ['--locomotive-cab', 'class-37'], tickMs: 500 });
  try {
    await cab.addInitScript(() => {
      const send = window.fetch;
      let first = true;
      window.fetch = async (...args) => {
        const response = await send(...args);
        if (first && args[0] === '/api/cab' && JSON.parse(args[1].body).action === 'emergency_stop') {
          first = false;
          await new Promise(resolve => { window.releaseStop = resolve; });
        }
        return response;
      };
    });
    await visit(cab, live.origin + '/cab');
    await controls(cab, '#live-start', 'start');
    const acquired = await controls(cab, '#live-acquire', 'acquire', 'acquired');
    const locks = passengerLocks(acquired);
    expect(Object.keys(locks).length).toBeGreaterThan(0);
    const button = cab.locator('#live-emergency-stop');
    await button.click();
    await cab.waitForFunction(() => Boolean(window.releaseStop));
    const first = await live.state();
    expect(passengerLocks(first)).toEqual(locks);
    expect(await button.isEnabled()).toBe(true);
    const repeated = await controls(cab, '#live-emergency-stop', 'emergency_stop');
    expect(first.state.emergency_stop_id).toBeGreaterThan(0);
    expect(repeated.state.emergency_stop_id).toBe(first.state.emergency_stop_id);
    await cab.evaluate(() => window.releaseStop());
    await expect(cab.locator('#emergency-detail')).toContainText('Standstill verified', { timeout: 10_000 });
    const stopped = await live.state();
    expect(stopped.state.emergency_stop_id).toBe(first.state.emergency_stop_id);
    expect(stopped.state.railway.locks).toEqual(first.state.railway.locks);
    expect(passengerLocks(stopped)).toEqual(locks);
    expect(stopped.state.railway.locomotives.every(train => train.speed_mm_per_tick === 0)).toBe(true);
  } finally {
    await live.close();
  }
});

test('Emergency stop stays available across accepted start and reset replies', async ({ page: cab }) => {
  const live = await launchMaryport({ args: ['--locomotive-cab', 'class-37'], tickMs: 250 });
  try {
    await cab.addInitScript(() => {
      const send = window.fetch;
      window.fetch = async (...args) => {
        const response = await send(...args);
        const action = args[0] === '/api/cab' && JSON.parse(args[1].body).action;
        if (action === 'start' || action === 'reset_emergency_stop') {
          await new Promise(resolve => { window.heldReply = { action, resolve }; });
        }
        return response;
      };
    });
    await visit(cab, live.origin + '/cab');
    let previous = 0;
    for (const [action, selector] of [['start', '#live-start'], ['reset_emergency_stop', '#live-reset-emergency-stop']]) {
      await cab.locator(selector).click();
      await cab.waitForFunction(name => window.heldReply?.action === name, action);
      const running = await live.state();
      expect(running.status).toBe('running');
      expect(running.state.emergency_stop).toBeFalsy();
      const button = cab.locator('#live-emergency-stop');
      expect(await button.isVisible()).toBe(true);
      expect(await button.isEnabled()).toBe(true);
      const stop = await controls(cab, '#live-emergency-stop', 'emergency_stop');
      expect(stop.state.emergency_stop_id).toBeGreaterThan(previous);
      previous = stop.state.emergency_stop_id;
      await cab.evaluate(() => window.heldReply.resolve());
      await expect(cab.locator('#emergency-detail')).toContainText('Standstill verified', { timeout: 10_000 });
      const held = await live.state();
      expect(held.state.emergency_stop_id).toBe(previous);
      expect(held.state.railway.locomotives.every(train => train.speed_mm_per_tick === 0)).toBe(true);
    }
  } finally {
    await live.close();
  }
});

test('A late heartbeat cannot dispatch power or reset over another cab’s stop', async ({ page: cab, context }) => {
  const live = await launchMaryport({ args: ['--locomotive-cab', 'class-37'], tickMs: 150 });
  try {
    const other = await context.newPage();
    await cab.addInitScript(() => {
      const send = window.fetch;
      window.afterHeartbeat = [];
      window.duringHeartbeat = [];
      window.fetch = async (...args) => {
        const action = args[0] === '/api/cab' && JSON.parse(args[1].body).action;
        if (['cab_drive', 'reset_emergency_stop'].includes(action)) {
          if (window.releaseHeartbeat) window.duringHeartbeat.push(action);
          if (window.released) window.afterHeartbeat.push(action);
        }
        const response = await send(...args);
        if (action === 'heartbeat' && window.holdNext) {
          window.holdNext = false;
          await new Promise(resolve => { window.releaseHeartbeat = resolve; });
          delete window.releaseHeartbeat;
        }
        return response;
      };
    });
    await Promise.all([visit(cab, live.origin + '/cab'), visit(other, live.origin + '/cab')]);
    await controls(cab, '#live-start', 'start');
    const taken = await controls(cab, '#live-acquire', 'acquire', 'acquired');
    const locks = passengerLocks(taken);
    expect(Object.keys(locks).length).toBeGreaterThan(0);
    const hold = async () => {
      await cab.evaluate(() => { window.holdNext = true; window.released = false; });
      await cab.waitForFunction(() => Boolean(window.releaseHeartbeat));
    };
    const release = async () => {
      const polled = cab.waitForResponse(response => response.url().endsWith('/api/state'));
      await cab.evaluate(() => { window.released = true; window.releaseHeartbeat(); });
      await polled;
    };
    await cab.locator('#desk-power').fill('65');
    await hold();
    await cab.locator('#desk-apply').click();
    await controls(other, '#live-emergency-stop', 'emergency_stop');
    await controls(other, '#live-reset-emergency-stop', 'reset_emergency_stop');
    await release();
    const reset = await live.state();
    expect(reset.locomotive_cab.drive.power).toBe(0);
    expect(reset.state.leases.passenger.requested_speed_mm_per_tick).toBe(0);
    expect(passengerLocks(reset)).toEqual(locks);

    await controls(other, '#live-emergency-stop', 'emergency_stop');
    const clear = cab.locator('#live-reset-emergency-stop');
    await expect(clear).toBeEnabled();
    await hold();
    await clear.click();
    const repeated = await controls(other, '#live-emergency-stop', 'emergency_stop');
    await release();
    const latest = await live.state();
    expect(latest.state.emergency_stop_id).toBe(repeated.state.emergency_stop_id);
    expect(passengerLocks(latest)).toEqual(locks);
    expect(await cab.evaluate(() => window.afterHeartbeat)).toEqual([]);
    expect(await cab.evaluate(() => window.duringHeartbeat)).toEqual(['cab_drive', 'reset_emergency_stop']);
  } finally {
    await live.close();
  }
});

test('An emergency stop preempts a queued horn during a slow heartbeat', async ({ page: cab }) => {
  const live = await launchMaryport({ args: ['--locomotive-cab', 'class-37'], tickMs: 500 });
  try {
    // Delay delivery of a successful heartbeat reply, keeping the server's real
    // lease active. A second click normally waits for the reply and runs once.
    await cab.addInitScript(() => {
      const send = window.fetch;
      window.fetch = async (...args) => {
        const response = await send(...args);
        if (args[0] === '/api/cab' && JSON.parse(args[1].body).action === 'heartbeat') {
          await new Promise(resolve => { window.releaseHeartbeat = resolve; });
          delete window.releaseHeartbeat;
        }
        return response;
      };
    });
    const actions = [];
    cab.on('request', request => {
      if (request.url().endsWith('/api/cab')) actions.push(request.postDataJSON().action);
    });
    await visit(cab, live.origin + '/cab');
    await controls(cab, '#live-start', 'start');
    await controls(cab, '#live-acquire', 'acquire', 'acquired');
    const horn = cab.locator('#desk-horn');
    for (const stop of [false, true]) {
      await cab.waitForFunction(() => Boolean(window.releaseHeartbeat));
      await horn.click();
      await expect(horn).toBeDisabled();
      expect(actions.filter(action => action === 'cab_horn')).toHaveLength(stop ? 1 : 0);
      if (stop) await controls(cab, '#live-emergency-stop', 'emergency_stop');
      await cab.evaluate(() => window.releaseHeartbeat());
      if (!stop) await expect(cab.locator('#live-feedback')).toHaveText('Horn sounded.');
    }
    await expect(cab.locator('#emergency-detail')).toContainText('Standstill verified', { timeout: 10_000 });
    expect(actions.filter(action => action === 'cab_horn')).toHaveLength(1);
    const stopped = await live.state();
    expect(stopped.locomotive_cab.horn_count).toBe(1);
    expect(Object.keys(passengerLocks(stopped)).length).toBeGreaterThan(0);
    expect(stopped.state.railway.locomotives.every(train => train.speed_mm_per_tick === 0)).toBe(true);
  } finally {
    await live.close();
  }
});
