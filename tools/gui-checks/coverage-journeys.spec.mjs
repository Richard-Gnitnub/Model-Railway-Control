import { execFile } from 'node:child_process';
import { readFile } from 'node:fs/promises';
import { createConnection } from 'node:net';
import { pathToFileURL } from 'node:url';
import { promisify } from 'node:util';
import { expect, test as base, visit, reload } from './coverage-fixture.mjs';
import { binaryPath, controllerOptions, displayPath, launchMaryport } from './support.mjs';

// Keep the earlier operating modes and their interlocks exercised alongside
// the automatic cab. Each case runs against its own virtual controller.
const test = base.extend({
  serve: async ({}, use) => {
    const servers = new Set();
    try {
      await use(async options => {
        const live = await launchMaryport(options);
        servers.add(live);
        return { ...live, async shutdown() { await live.close(); servers.delete(live); } };
      });
    } finally {
      await Promise.all([...servers].map(server => server.close()));
    }
  },
});

const wait = { timeout: 15_000 };
const train = (snapshot, id = 'passenger') => snapshot.state.railway.locomotives.find(t => t.id === id);
const locks = (snapshot, id = 'passenger') =>
  Object.fromEntries(Object.entries(snapshot.state.railway.locks).filter(([, lock]) => lock.locomotive === id));

async function openViews(live, cab, tv) {
  await Promise.all([visit(cab, live.origin + '/cab'), visit(tv, live.origin + '/tv')]);
  await expect(tv.locator('#mode-status')).toHaveText('Live simulation');
}

async function send(cab, selector, action, outcome = 'applied') {
  const [response] = await Promise.all([
    cab.waitForResponse(r => r.url().endsWith('/api/cab') && r.request().postDataJSON().action === action),
    cab.locator(selector).click(),
  ]);
  expect(response.status()).toBe(200);
  const result = await response.json();
  expect(result.outcome).toBe(outcome);
  return result.snapshot;
}

test('keyboard replay respects focused controls and stops or repeats at the last frame', async ({ page }) => {
  await page.emulateMedia({ reducedMotion: 'reduce' });
  await page.setViewportSize({ width: 360, height: 800 });
  await visit(page, pathToFileURL(displayPath).href);
  const scrub = page.locator('#scrub');
  const play = page.locator('#play');
  const repeat = page.locator('#repeat');
  const last = await scrub.getAttribute('max');
  await expect(scrub).toHaveValue('0');
  await page.keyboard.press('ArrowRight');
  await expect(scrub).toHaveValue('1');
  await page.keyboard.press('ArrowLeft');
  await expect(scrub).toHaveValue('0');
  await scrub.press('ArrowRight');
  await expect(scrub).toHaveValue('1');
  await repeat.uncheck();
  await page.locator('#speed').selectOption('4');
  await scrub.press('End');
  await scrub.press('ArrowLeft');
  await page.getByRole('heading', { level: 1 }).click();
  await page.keyboard.press('Space');
  await expect(play).toHaveAttribute('aria-label', 'Pause');
  await expect(scrub).toHaveValue(last);
  await expect(play).toHaveAttribute('aria-label', 'Play');
  await expect(scrub).toHaveValue(last);
  await repeat.check();
  await scrub.press('ArrowLeft');
  await play.click();
  await expect(scrub).toHaveValue(last);
  await expect.poll(() => scrub.inputValue(), { intervals: [50] }).toBe('0');
  await expect(play).toHaveAttribute('aria-label', 'Pause');
});

test('speech failures preserve the draft and a reverse request cannot override the timetable',
  async ({ page: cab, serve }) => {
    const live = await serve({ args: ['--live-language'], tickMs: 15_000 });
    // Simulate only browser speech APIs. No microphone, account or speech service is needed.
    await cab.addInitScript(() => {
      window.SpeechRecognition = class {
        static async available() { return 'downloadable'; }
        static install(options) {
          window.packOptions = options;
          return new Promise((resolve, reject) => { window.pack = { resolve, reject }; });
        }
        processLocally = false;
        start() {
          if (window.failStart) throw new Error('Device busy');
          window.recognizer = this;
        }
        stop() {
          if (window.failStop) throw new Error('Device disconnected');
          this.onend();
        }
        abort() { window.aborted = true; }
      };
    });
    const submitted = [];
    cab.on('request', request => {
      if (request.url().endsWith('/api/cab') && request.postDataJSON().action === 'language_command') {
        submitted.push(request.postDataJSON());
      }
    });
    await visit(cab, live.origin + '/cab');
    const draft = cab.locator('#language-text');
    const status = cab.locator('#language-voice-status');
    const mic = cab.locator('#language-microphone');
    const pack = cab.locator('#language-offline');
    const submit = cab.locator('#language-submit');
    await draft.fill('Reverse passenger');
    await draft.press('Shift+Tab');
    await expect(cab.locator('#language-panel summary')).toBeFocused();
    for (const result of ['declined', 'interrupted', 'installed']) {
      await pack.click();
      await expect(pack).toBeDisabled();
      await expect(mic).toBeDisabled();
      await expect(status).toContainText('Installing');
      expect(await cab.evaluate(() => window.packOptions)).toEqual({ langs: ['en-GB'], processLocally: true });
      await cab.evaluate(choice => {
        if (choice === 'interrupted') window.pack.reject(new Error('Download interrupted'));
        else window.pack.resolve(choice === 'installed');
      }, result);
      await expect(status).toContainText(result === 'installed' ? 'speech is ready' : 'could not be installed');
    }
    await expect(pack).toBeHidden();
    await mic.click();
    expect(await cab.evaluate(() => window.recognizer.processLocally)).toBe(true);
    await expect(draft).toBeDisabled();
    await mic.click();
    await expect(status).toContainText('No transcript received');
    await mic.click();
    await cab.evaluate(() => {
      window.recognizer.onresult({ results: [Object.assign([{ transcript: 'Send passenger via Up main' }], { isFinal: false })] });
      window.recognizer.onnomatch();
      window.recognizer.onend();
    });
    await expect(status).toContainText('No speech matched');
    await mic.click();
    await cab.evaluate(() => window.recognizer.onerror({ error: 'not-allowed' }));
    await expect(status).toContainText('Microphone permission denied');
    await mic.click();
    await cab.evaluate(() => { window.failStop = true; });
    await mic.click();
    await expect(status).toContainText('Speech recognition stopped');
    await cab.evaluate(() => { window.failStart = true; });
    await mic.click();
    await expect(status).toContainText('Could not start speech recognition');
    await expect(draft).toHaveValue('Reverse passenger');
    await expect(submit).toBeDisabled();
    const before = await send(cab, '#live-start', 'start');
    expect(submitted).toHaveLength(0);
    await submit.click();
    await expect(cab.locator('#language-outcome')).toContainText('The timetable controls the train');
    await expect(cab.locator('#language-intent')).toHaveText('Interpreted: reverse Passenger.');
    expect(submitted).toHaveLength(1);
    expect(submitted[0]).toMatchObject({ source: 'text', text: 'Reverse passenger' });
    expect(train(await live.state())).toEqual(train(before));
  });

test('losing the connection aborts recognition and late speech cannot dispatch a train',
  async ({ page: cab, serve }) => {
    const live = await serve({ args: ['--live-language'], tickMs: 15_000 });
    await cab.addInitScript(() => {
      window.SpeechRecognition = class {
        start() { window.pendingSpeech = this; }
        abort() { window.cancelled = true; }
      };
    });
    await visit(cab, live.origin + '/cab');
    await send(cab, '#live-start', 'start');
    const draft = cab.locator('#language-text');
    await draft.fill('Reverse passenger');
    await cab.locator('#language-microphone').click();
    await expect(draft).toBeDisabled();
    await cab.route('**/api/state', route => route.fulfill({ status: 503 }));
    await expect(cab.locator('#mode-status')).toHaveText('Connection lost');
    expect(await cab.evaluate(() => window.cancelled)).toBe(true);
    await cab.evaluate(() => {
      const speech = window.pendingSpeech;
      speech.onresult({ results: [Object.assign([{ transcript: 'Send passenger via Up main' }], { isFinal: true })] });
      speech.onerror({ error: 'network' });
      speech.onend();
    });
    await expect(cab.locator('#language-submit')).toBeDisabled();
    await cab.unroute('**/api/state');
    await expect(draft).toBeEditable();
    await expect(draft).toHaveValue('Reverse passenger');
    await cab.route('**/api/cab', route => route.fulfill({ status: 409, json: { error: 'Session changed.' } }));
    await cab.locator('#language-submit').click();
    await expect(cab.locator('#language-outcome')).toHaveText('Refused · Session changed.');
    expect(train(await live.state()).active_route).toBeNull();
  });

test('a paired cab can download a finished replay and loses controls when authorisation expires',
  async ({ page: tv, context, serve }) => {
    const live = await serve({ operator: true, args: ['--live-language'], tickMs: 25 });
    const phone = await context.newPage();
    await phone.setViewportSize({ width: 390, height: 844 });
    await visit(tv, live.origin + '/tv');
    const link = tv.locator('#operator-pair-link');
    await tv.locator('#operator-pair').click();
    const invite = await link.getAttribute('href');
    await tv.locator('#operator-pair-close').click();
    await expect(link).not.toHaveAttribute('href');
    await tv.locator('#operator-pair').click();
    await tv.route('**/api/state', route => route.abort());
    await expect(tv.locator('#operator-pair-dialog')).toBeHidden();
    await expect(tv.locator('#operator-pair')).toBeDisabled();
    await expect(tv.locator('#operator-progress')).toHaveText('Last received timetable');
    await tv.unroute('**/api/state');
    await expect(tv.locator('#operator-pair')).toBeEnabled();

    // A retry of the metadata probe must retain the invitation but clear it from the address bar.
    await phone.route('**/api/operator', route => route.fulfill({ status: 503 }), { times: 1 });
    await visit(phone, invite);
    expect(new URL(phone.url()).hash).toBe('');
    await expect(phone.locator('#live-start')).toBeEnabled();
    await expect(phone.locator('#language-microphone')).toBeDisabled();
    await expect(phone.locator('#language-voice-status')).toContainText('localhost or HTTPS');
    await reload(phone);
    await expect(phone.locator('#live-start')).toBeEnabled();
    const replay = phone.locator('#live-recording');
    await expect(replay).toBeHidden();
    await send(phone, '#live-start', 'start');
    await expect(replay).toBeVisible(wait);
    await expect(tv.locator('#operator-services [data-train="passenger"]')).toContainText('Finished');
    await phone.route('**/api/replay', route => route.fulfill({ status: 503 }), { times: 1 });
    await replay.click();
    await expect(phone.locator('#live-feedback')).toContainText('Recording unavailable');
    const [download] = await Promise.all([phone.waitForEvent('download'), replay.click()]);
    expect(download.suggestedFilename()).toBe('maryport-operating-session.json');
    const report = JSON.parse(await readFile(await download.path(), 'utf8'));
    const timetable = (await live.state()).operating_session;
    expect(report.operating_session).toEqual(timetable);
    expect(timetable.movements.every(m => m.status === 'completed')).toBe(true);
    await phone.route('**/api/state', route => route.fulfill({ status: 403 }), { times: 1 });
    await expect(phone.locator('#operator-pairing')).toBeVisible();
    await expect(replay).toBeHidden();
    await expect(phone.locator('#live-reset')).toBeDisabled();
    await reload(phone);
    await expect(phone.locator('#live-owner')).toHaveText('Observer access');

    // A second paired device may lose permission between the poll and the command.
    const other = await context.newPage();
    await visit(other, invite);
    await expect(other.locator('#live-reset')).toBeEnabled();
    await other.route('**/api/cab', route => route.fulfill({ status: 403, json: { error: 'Please pair again.' } }));
    await other.locator('#live-reset').click();
    await expect(other.locator('#operator-pairing')).toBeVisible();
    await expect(other.locator('#live-reset')).toBeDisabled();
    expect((await live.state()).status).toBe('complete');
  });

test('loss of the WiThrottle connection stops the shunter under lock before local recovery',
  async ({ page: cab, context, serve }) => {
    const live = await serve({ withrottle: true, operator: true, args: ['--engine-driver-demo'], tickMs: 300 });
    const tv = await context.newPage();
    await openViews(live, cab, tv);
    const socket = createConnection({ port: live.throttlePort, host: '127.0.0.1' });
    let replies = '';
    socket.setEncoding('utf8').on('data', chunk => { replies += chunk; });
    try {
      socket.write('NEngineDriver\nHUbrowser-journey\n');
      await expect.poll(() => replies).toContain('RL2');
      await expect(cab.locator('#live-start')).toHaveText('Start Engine Driver timetable');
      await send(cab, '#live-start', 'start');
      await expect.poll(async () => {
        const shunter = train(await live.state(), 'shunter');
        return shunter.active_route === 'shunt-to-siding' && shunter.speed_mm_per_tick > 0;
      }, wait).toBe(true);
      socket.write('M0+S3<;>Eshunter\n');
      await expect.poll(() => replies).toContain('M0+S3<;>');
      const card = tv.locator('#operator-services [data-train="shunter"]');
      await expect(card.locator('[data-owner]')).toHaveText('WiThrottle cab');
      await expect(cab.locator('#trains [data-train="shunter"] .train-owner')).toHaveText('WiThrottle cab');
      await expect(cab.locator('#live-acquire')).toBeDisabled();
      const held = locks(await live.state(), 'shunter');
      expect(held).toHaveProperty('block:goods-siding');
      socket.destroy();
      await expect(card).toContainText('Cab disconnected. Route retained.');
      await expect(cab.locator('#live-owner')).toHaveText('Stopped after cab disconnect');
      const stopped = await live.state();
      expect(train(stopped, 'shunter').speed_mm_per_tick).toBe(0);
      expect(locks(stopped, 'shunter')).toEqual(held);
      await expect(cab.locator('#live-acquire')).toHaveText('Recover cab');
      const recovered = await send(cab, '#live-acquire', 'acquire', 'acquired');
      expect(locks(recovered, 'shunter')).toEqual(held);
      const released = await send(cab, '#live-release', 'release', 'released');
      expect(released.state.leases.shunter.owner).toBe('automation');
      await expect(card.locator('[data-owner]')).toHaveText('Automation');
    } finally {
      socket.destroy();
    }
  });

test('the point pilot holds the lift-out at red through disagreement, disconnection and restoration',
  async ({ page: cab, context, serve }) => {
    const live = await serve({ args: ['--point-proof-pilot'], tickMs: 160 });
    const tv = await context.newPage();
    await openViews(live, cab, tv);
    const aspect = tv.locator('#signal-aspect');
    const observed = tv.locator('#point-proof-observed');
    await expect(aspect).toHaveText('Red · Stop');
    await send(cab, '#live-start-drill', 'start_drill');
    await expect(aspect).toHaveText('Green · Proceed', wait);
    await expect(tv.locator('#point-proof-status')).toHaveText('Point disagreement', wait);
    await expect(tv.locator('#point-proof-commanded')).toHaveText('Reverse');
    await expect(observed).toHaveText('Normal');
    await expect(aspect).toHaveText('Red · Stop');
    const ack = cab.locator('#live-acknowledge-point-proof');
    await expect(ack).toBeDisabled();
    await expect.poll(async () => train(await live.state()).speed_mm_per_tick).toBe(0);
    const stopped = await live.state();
    expect(train(stopped).block).toBe('up-east');
    expect(locks(stopped)).toHaveProperty('point:xo2-up');
    await tv.route('**/api/state', route => route.abort());
    await expect(observed).toHaveText('Unavailable');
    await expect(aspect).toHaveText('Unavailable');
    await tv.unroute('**/api/state');
    await expect(observed).toHaveText('Normal');
    const sampled = await send(cab, '#live-restore-point-feedback', 'restore_point_feedback');
    await expect(tv.locator('#point-proof-status')).toHaveText('Awaiting acknowledgement');
    await expect(observed).toHaveText('Reverse');
    await expect(aspect).toHaveText('Red · Stop');
    expect(locks(sampled)).toEqual(locks(stopped));
    expect(sampled.state.railway.occupancy['up-ne-liftout']).toBeNull();
    const cleared = await send(cab, '#live-acknowledge-point-proof', 'acknowledge_point_proof');
    expect(cleared.state.signal.aspect).toBe('green');
    await expect(tv.locator('#point-proof-status')).toHaveText('Position proved');
    await expect(cab.locator('#live-recording')).toBeVisible(wait);
    await expect(aspect).toHaveText('Red · Stop');
  });

test('the installed braking profile stops the passenger under lock and replays the cab download byte for byte',
  async ({ page: cab, context, serve }) => {
    const live = await serve({ withrottle: true, tickMs: 90,
      args: ['--braking-profile', 'tests/fixtures/maryport-braking-profile.json'] });
    const tv = await context.newPage();
    await openViews(live, cab, tv);
    await expect(cab.locator('#live-start-drill')).toHaveText('Start braking pilot');
    await send(cab, '#live-start-drill', 'start_drill');
    await expect(tv.locator('#detector-headline')).toContainText('Unknown', wait);
    await expect.poll(async () => train(await live.state()).speed_mm_per_tick).toBe(0);
    const stopped = await live.state();
    expect(train(stopped)).toMatchObject({ block: 'up-east', position_mm: 89 });
    expect(locks(stopped)).toHaveProperty('block:up-ne-liftout');
    await expect(cab.locator('#live-acknowledge-detector')).toBeDisabled();
    const fresh = await send(cab, '#live-restore-feedback', 'restore_feedback');
    expect(locks(fresh)).toEqual(locks(stopped));
    await send(cab, '#live-acknowledge-detector', 'acknowledge_detector');
    const link = cab.locator('#live-recording');
    await expect(link).toBeVisible(wait);
    const [download] = await Promise.all([cab.waitForEvent('download'), link.click()]);
    const path = await download.path();
    const bytes = await readFile(path);
    const { stdout } = await promisify(execFile)(binaryPath, ['replay', path], {
      ...controllerOptions, encoding: 'buffer', maxBuffer: bytes.length + 1,
    });
    expect(stdout.equals(bytes)).toBe(true);
  });

test('a detector checkpoint discards pre-restart clearance and keeps passenger locks until acknowledgement',
  async ({ page: cab, context, serve }, info) => {
    const options = { checkpoint: info.outputPath('detector.json'), tickMs: 90 };
    const first = await serve(options);
    const tv = await context.newPage();
    await openViews(first, cab, tv);
    await send(cab, '#live-start-drill', 'start_drill');
    await expect(tv.locator('#detector-headline')).toContainText('Unknown', wait);
    const ack = cab.locator('#live-acknowledge-detector');
    await expect(ack).toBeDisabled();
    await expect.poll(async () => train(await first.state()).speed_mm_per_tick).toBe(0);
    const fresh = await send(cab, '#live-restore-feedback', 'restore_feedback');
    await expect(tv.locator('#detector-headline')).toContainText('Awaiting acknowledgement');
    await expect(ack).toBeEnabled();
    const retained = locks(fresh);
    expect(retained).toHaveProperty('block:up-ne-liftout');
    await first.shutdown();
    const next = await serve({ ...options, recover: true });
    await openViews(next, cab, tv);
    await expect(tv.locator('#detector-headline')).toHaveText('Recovery required');
    await expect(tv.locator('#detector-detail')).toContainText('Unknown. Fresh feedback required.');
    await expect(ack).toBeDisabled();
    const restored = await send(cab, '#live-restore-feedback', 'restore_feedback');
    expect(restored.run_id).not.toBe(fresh.run_id);
    expect(locks(restored)).toEqual(retained);
    await expect(tv.locator('#detector-detail')).toContainText('feedback is fresh. Cab acknowledgement required.');
    await send(cab, '#live-acknowledge-detector', 'acknowledge_detector');
    await expect(tv.locator('#detector-status')).toBeHidden();
    await expect(cab.locator('#live-recording')).toBeVisible(wait);
    expect((await next.state()).state.railway.locks).toEqual({});
  });

test('an occupied siding survives restart and stale feedback cannot clear the wagon',
  async ({ page: cab, context, serve }, info) => {
    const options = { args: ['--siding-restart-drill'], checkpoint: info.outputPath('siding.json'), tickMs: 60 };
    const first = await serve(options);
    const tv = await context.newPage();
    await openViews(first, cab, tv);
    await send(cab, '#live-start-drill', 'start_drill');
    await expect(cab.locator('#live-run-status')).toContainText('Checkpoint ready', wait);
    await expect(tv.locator('#siding-feedback-status')).toHaveText('Detector disagreement');
    await expect(tv.locator('#siding-feedback-reported')).toHaveText('Clear');
    await expect(tv.locator('#siding-feedback-known')).toHaveText('Occupied');
    const held = await first.state();
    expect(Object.keys(locks(held)).length).toBeGreaterThan(0);
    await first.shutdown();
    await expect(tv.locator('#siding-feedback-status')).toHaveText('Feedback unavailable');
    const next = await serve({ ...options, recover: true });
    await openViews(next, cab, tv);
    await expect(tv.locator('#siding-feedback-status')).toHaveText('Stale feedback');
    await expect(tv.locator('#detector-detail')).toContainText('Fresh occupied siding feedback required.');
    await send(cab, '#live-test-stale-siding-feedback', 'test_stale_siding_feedback', 'unreconciled');
    await expect(cab.locator('#live-feedback')).toHaveText('Stale siding feedback rejected.');
    await expect(cab.locator('#live-acknowledge-siding-recovery')).toBeDisabled();
    const fresh = await send(cab, '#live-restore-siding-feedback', 'restore_siding_feedback');
    expect(locks(fresh)).toEqual(locks(held));
    await expect(tv.locator('#detector-detail')).toContainText('Cab acknowledgement required.');
    await expect(tv.locator('#siding-feedback-status')).toHaveText('Feedback agrees');
    await send(cab, '#live-acknowledge-siding-recovery', 'acknowledge_siding_recovery');
    await expect(cab.locator('#live-recording')).toBeVisible(wait);
    const complete = await next.state();
    expect(complete.state.railway.occupancy['goods-siding']).toBe('wagon');
    expect(complete.state.railway.wagon).toEqual(held.state.railway.wagon);
    expect(complete.state.railway.locks).toEqual({});
  });

test('a false clear needs an occupied reading even after the passenger has finished',
  async ({ page: cab, serve }) => {
    const live = await serve({ args: ['--false-clear-drill'], tickMs: 50 });
    await visit(cab, live.origin + '/cab');
    await send(cab, '#live-start-drill', 'start_drill');
    const restore = cab.locator('#live-restore-siding-feedback');
    await expect(restore).toBeEnabled(wait);
    await expect(cab.locator('#siding-feedback-status')).toHaveText('Detector disagreement');
    await expect(cab.locator('#live-recording')).toBeHidden();
    const stopped = await live.state();
    expect(train(stopped)).toMatchObject({ block: 'down-platform', speed_mm_per_tick: 0 });
    expect(stopped.state.railway.occupancy['goods-siding']).toBe('wagon');
    await send(cab, '#live-restore-siding-feedback', 'restore_siding_feedback');
    await expect(cab.locator('#siding-feedback-reported')).toHaveText('Occupied');
    await expect(cab.locator('#live-recording')).toBeVisible();
    expect((await live.state()).state.railway.wagon).toEqual(stopped.state.railway.wagon);
  });

test('the earlier separation drill needs standstill, fresh occupancy and coupler contact before recovery',
  async ({ page: cab, serve }) => {
    const live = await serve({ args: ['--separation-recovery-drill'], tickMs: 35 });
    await visit(cab, live.origin + '/cab');
    await send(cab, '#live-start-drill', 'start_drill');
    await expect(cab.locator('#live-restore-siding-feedback')).toBeEnabled(wait);
    const held = locks(await live.state(), 'shunter');
    expect(held).toHaveProperty('block:goods-siding');
    const recouple = cab.locator('#live-recouple-separated-wagon');
    const ack = cab.locator('#live-acknowledge-separation-recovery');
    await expect(cab.locator('#live-confirm-separation-contact')).toBeDisabled();
    await send(cab, '#live-restore-siding-feedback', 'restore_siding_feedback');
    await expect(recouple).toBeDisabled();
    await send(cab, '#live-confirm-separation-contact', 'confirm_separation_contact');
    await expect(ack).toBeDisabled();
    const attached = await send(cab, '#live-recouple-separated-wagon', 'recouple_separated_wagon');
    expect(locks(attached, 'shunter')).toEqual(held);
    expect(attached.state.railway.wagon.attached_to).toBe('shunter');
    await send(cab, '#live-acknowledge-separation-recovery', 'acknowledge_separation_recovery');
    await expect(cab.locator('#live-recording')).toBeVisible(wait);
    expect((await live.state()).state.railway.occupancy['goods-siding']).toBeNull();
  });

test('the operator TV keeps red protection through signal restoration until the cab acknowledges',
  async ({ page: cab, context, serve }) => {
    const live = await serve({ operator: true, tickMs: 100 });
    const tv = await context.newPage();
    await openViews(live, cab, tv);
    await send(cab, '#live-start-drill', 'start_drill');
    const card = tv.locator('#operator-services [data-train="passenger"]');
    await expect(card).toContainText('Red at', wait);
    await expect(cab.locator('#live-restore-signal-proof')).toBeEnabled(wait);
    const stopped = await live.state();
    expect(train(stopped)).toMatchObject({ block: 'up-east', speed_mm_per_tick: 0 });
    expect(locks(stopped)).toHaveProperty('block:up-ne-liftout');
    const restored = await send(cab, '#live-restore-signal-proof', 'restore_signal_proof');
    await expect(card).toContainText('Signal proof restored. Acknowledgement required.');
    expect(restored.state.route_signals.find(signal => signal.id === 'up-lift-out'))
      .toMatchObject({ aspect: 'red', holds_movement: true });
    expect(locks(restored)).toEqual(locks(stopped));
    await send(cab, '#live-acknowledge-signal-proof', 'acknowledge_signal_proof');
    await expect(card).not.toContainText('Acknowledgement required.');
    await expect.poll(async () => train(await live.state()).speed_mm_per_tick).toBeGreaterThan(0);
  });

test('the low adhesion cab and TV agree on slip, measured stopping distance and sanding',
  async ({ page: cab, context, serve }) => {
    const live = await serve({ args: ['--driving-physics', 'low-adhesion'], tickMs: 500 });
    const tv = await context.newPage();
    await tv.setViewportSize({ width: 1920, height: 1080 });
    await openViews(live, cab, tv);
    const sand = cab.locator('#live-sand');
    await expect(sand).toBeDisabled();
    await send(cab, '#live-start', 'start');
    await expect(tv.locator('#traction-title')).toContainText('Low adhesion');
    await expect(tv.locator('#traction-mass')).toHaveText('120 t');
    await expect(tv.locator('#traction-slip')).toBeVisible(wait);
    // Match the loaded brake trial in maryport_driving_physics_cli.rs. The first
    // tick of wheel slip alone may be too slow for a measurable stopping distance.
    await expect.poll(async () => {
      const passenger = train(await live.state());
      return passenger.block === 'up-east' && passenger.position_mm >= 1800 && passenger.speed_mm_per_tick === 300;
    }, { timeout: 20_000, intervals: [100] }).toBe(true);
    await send(cab, '#live-acquire', 'acquire', 'acquired');
    const braking = await send(cab, '#live-stop', 'speed');
    await expect(tv.locator('#traction-distance')).toContainText('verified', wait);
    const stopped = await live.state();
    expect(train(stopped).speed_mm_per_tick).toBe(0);
    expect(stopped.physics_stop.distance_mm).toBeGreaterThan(0);
    await expect(tv.locator('#traction-distance')).toHaveText(
      stopped.physics_stop.distance_mm.toLocaleString('en-GB') + ' mm · verified');
    await send(cab, '#live-sand', 'sand');
    await expect(sand).toHaveAttribute('aria-pressed', 'true');
    await expect(tv.locator('#traction-sand')).toBeVisible();
    await expect(tv.locator('#traction-slip')).toBeHidden();
    const released = await send(cab, '#live-sand', 'sand');
    await expect(sand).toHaveAttribute('aria-pressed', 'false');
    await expect(tv.locator('#traction-sand')).toBeHidden();
    expect(locks(released)).toEqual(locks(braking));
    await send(cab, '#live-release', 'release', 'released');
  });

test('cancelled scene edits and a lost start request leave the session unchanged and recoverable',
  async ({ page: cab, serve }) => {
    const live = await serve({ args: ['--layout-effects'], tickMs: 400 });
    // A legacy controller without phone metadata is reachable again after the first failed probe.
    await cab.route('**/api/operator', route => route.fulfill({ status: 404 }));
    await cab.route('**/api/operator', route => route.abort(), { times: 1 });
    await visit(cab, live.origin + '/cab');
    await expect(cab.locator('#live-start')).toBeEnabled();
    await cab.locator('#scene-sliders-toggle').click();
    const weather = cab.locator('#layout-weather-slider');
    const original = await weather.inputValue();
    await weather.evaluate(slider => {
      slider.value = slider.value === '0' ? '1' : '0';
      slider.dispatchEvent(new Event('input', { bubbles: true }));
    });
    await expect(weather).not.toHaveValue(original);
    await weather.dispatchEvent('pointercancel');
    await expect(weather).toHaveValue(original);
    let disconnected = false;
    await cab.route('**/api/state', route => disconnected ? route.abort() : route.continue());
    await cab.route('**/api/cab', route => { disconnected = true; return route.abort(); }, { times: 1 });
    await cab.locator('#live-start').click();
    await expect(cab.locator('#live-feedback')).toContainText('Live connection lost.');
    await expect(cab.locator('#live-start')).toBeDisabled();
    expect((await live.state()).status).toBe('ready');
    disconnected = false;
    await expect(cab.locator('#live-start')).toBeEnabled();
    const run = await send(cab, '#live-start', 'start');
    expect(run.status).toBe('running');
    expect(run.layout_effects.weather).toBe('clear');
  });
