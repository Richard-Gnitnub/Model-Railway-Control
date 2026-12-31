import { execFile } from 'node:child_process';
import { mkdtemp, rm, stat, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { promisify } from 'node:util';
import { expect, test, visit, closePage } from './coverage-fixture.mjs';
import { binaryPath, displayPath, launchMaryport } from './support.mjs';

const run = promisify(execFile);
const repository = fileURLToPath(new URL('../../', import.meta.url));

function expectNoBrowserErrors(page) {
  const errors = [];
  page.on('pageerror', error => errors.push(error.message));
  return () => expect(errors).toEqual([]);
}

async function trackGeometry(page) {
  return page.locator('#layout-map').evaluate(map => {
    const { height, top, width } = map.getBoundingClientRect();
    return {
      top,
      width,
      height,
      overflow: Math.max(0, document.documentElement.scrollWidth - window.innerWidth),
    };
  });
}

async function sidebarGeometry(page) {
  return page.locator('#train-panel').evaluate(side => {
    const bounds = element => {
      const { x, y, width, height } = element.getBoundingClientRect();
      return { x, y, width, height };
    };
    return {
      side: bounds(side),
      signals: bounds(side.querySelector('#route-signal-title')),
      cards: Array.from(side.querySelectorAll('[data-signal]'), bounds),
      locks: bounds(side.querySelector('#authority-title')),
    };
  });
}

test('standalone replay changes scenarios and plays without network requests', async ({ page }) => {
  const noErrors = expectNoBrowserErrors(page);
  const requests = [];
  await page.route(/^https?:/, route => {
    requests.push(route.request().url());
    return route.abort();
  });
  await page.emulateMedia({ reducedMotion: 'reduce' });
  await visit(page, pathToFileURL(displayPath).href);
  await expect(page.locator('#scenario-title')).toHaveText('Maryport R13');
  await page.getByRole('combobox', { name: 'Scenario' }).selectOption({ label: 'Maryport R12' });
  await expect(page.locator('#scenario-title')).toHaveText('Maryport R12');
  await expect(page.locator('#replay-controls')).toBeVisible();
  await expect(page.locator('#cab-panel')).toBeHidden();
  const position = page.getByRole('slider', { name: 'Replay position' });
  await expect(position).toHaveValue('0');
  await page.getByRole('button', { name: 'Next frame' }).click();
  await expect(position).toHaveValue('1');
  await page.getByRole('button', { name: 'Previous frame' }).click();
  await expect(position).toHaveValue('0');

  await page.getByRole('combobox', { name: 'Scenario' }).selectOption({ label: 'Eight-train timetable' });
  await expect(page.locator('#scenario-title')).toHaveText('Eight-train timetable');
  await expect(page.locator('#trains > li')).toHaveCount(8);
  await position.focus();
  await position.press('End');
  await expect(page.getByRole('button', { name: 'Next frame' })).toBeDisabled();
  await expect(page.locator('#arrivals')).toHaveText('12 / 12 services arrived');
  await page.getByRole('button', { name: 'Restart' }).click();
  await expect(position).toHaveValue('0');
  await page.getByRole('combobox', { name: 'Speed' }).selectOption('4');
  await page.getByRole('button', { name: 'Play', exact: true }).click();
  await expect(position).not.toHaveValue('0');
  await page.getByRole('button', { name: 'Pause', exact: true }).click();
  expect(requests).toEqual([]);
  noErrors();
});

async function writeRadioClip(directory, kind, samples) {
  const clip = join(directory, `${kind}.wav`);
  await run('python3', ['-c', `import sys, wave
with wave.open(sys.argv[1], "wb") as clip:
    clip.setparams((1, 2, 8000, 0, "NONE", "not compressed"))
    clip.writeframes(bytes((1, 0)) * int(sys.argv[2]))`, clip, String(samples)]);
  return clip;
}

async function buildRadioTV(directory, kind, samples) {
  const clip = await writeRadioClip(directory, kind, samples);
  const withVoice = join(directory, 'tv.html');
  await run('python3', ['tools/tv-display/build-data.py', binaryPath, 'tests/fixtures', '--html',
    withVoice, '--radio-voices', directory], { cwd: repository });
  return { clip, withVoice };
}

test('TV plays a verified wagon set-out call once and drops it if proof changes while queued', async ({ page, context }) => {
  const directory = await mkdtemp(join(tmpdir(), 'maryport-set-out-'));
  try {
    const { clip, withVoice } = await buildRadioTV(directory, 'wagon_set_out', 1);

    const brake = join(repository, 'tools/tv-display/sound/brake_test.wav');
    await page.addInitScript(({ wagonSize, brakeSize }) => {
      const heard = [];
      let playing;
      const node = () => ({
        threshold: {}, ratio: {}, gain: {}, frequency: {}, pan: {},
        connect: destination => destination, disconnect() {},
      });
      window.radioProbe = { heard, finish: () => playing?.onended?.() };
      // Hold each radio source until the test finishes it. The real TV renderer,
      // packer and audio scheduler still handle the cue and its constituent bytes.
      window.AudioContext = class {
        state = 'running';
        destination = node();
        resume() {}
        addEventListener() {}
        createGain = node;
        createDynamicsCompressor = node;
        createBiquadFilter = node;
        createStereoPanner = node;
        decodeAudioData(bytes) {
          return bytes.byteLength === wagonSize ? 'wagon_set_out'
            : bytes.byteLength === brakeSize ? 'brake_test' : 'other';
        }
        createBufferSource() {
          return Object.assign(node(), {
            start() { heard.push(this.buffer); playing = this; },
            stop() { queueMicrotask(() => this.onended?.()); },
          });
        }
      };
    }, { wagonSize: (await stat(clip)).size, brakeSize: (await stat(brake)).size });

    const live = await launchMaryport({ args: ['--layout-effects'], tickMs: 150 });
    try {
      const noErrors = expectNoBrowserErrors(page);
      const cab = await context.newPage();
      await visit(cab, `${live.origin}/cab`);
      await cab.getByRole('button', { name: 'Start signalled timetable', exact: true }).click();
      let parked;
      await expect.poll(async () => {
        parked = await live.state();
        const { locomotives, wagon } = parked.state.railway;
        const shunter = locomotives.find(train => train.id === 'shunter');
        return shunter.block === 'headshunt' && !shunter.active_route && shunter.speed_mm_per_tick === 0
          && wagon?.block === 'goods-siding' && !wagon.attached_to;
      }, { intervals: [80], timeout: 15000 }).toBe(true);

      let frame = { ...parked, layout_effects: { ...parked.layout_effects, cues: [] } };
      await page.route('**/tv', route => route.fulfill({ path: withVoice, contentType: 'text/html' }));
      await page.route('**/api/state', route => route.fulfill({ json: frame }));
      await visit(page, `${live.origin}/tv`);
      const sound = page.getByRole('button', { name: 'Layout sound' });
      await sound.click();
      await expect(sound).toHaveAttribute('aria-pressed', 'true');
      const heard = () => page.evaluate(() => window.radioProbe.heard);
      const finish = () => page.evaluate(() => window.radioProbe.finish());
      const cue = (id, tick, kind) => ({ id, tick, kind, locomotive: 'shunter', block: 'headshunt' });

      async function publish(tick, cues, { clear = false, moving = false } = {}) {
        const state = structuredClone(parked.state);
        state.railway.tick = tick;
        state.siding_detector = {
          block: 'goods-siding', reported: clear ? 'clear' : 'occupied', sample_id: 1, disagreement: clear,
        };
        if (moving) state.railway.locomotives.find(train => train.id === 'shunter').speed_mm_per_tick = 1;
        frame = { ...parked, revision: tick, state, layout_effects: { ...parked.layout_effects, cues } };
        await expect(page.locator('#tick')).toHaveText(String(tick));
      }

      const first = [cue(1, 100, 'brake_test'), cue(2, 100, 'wagon_set_out')];
      await publish(100, first);
      await expect(page.locator('#layout-crew-caption')).toContainText('Crew reported one wagon left in the goods siding.');
      await expect(page.locator('#siding-feedback')).toBeHidden();
      expect(await heard()).toEqual(['brake_test']);
      await finish();
      expect(await heard()).toEqual(['brake_test', 'wagon_set_out']);
      await finish();
      await publish(101, first);
      expect(await heard()).toEqual(['brake_test', 'wagon_set_out']);

      const second = [cue(3, 102, 'brake_test'), cue(4, 102, 'wagon_set_out')];
      await publish(102, second);
      await publish(103, second, { clear: true });
      await finish();
      await publish(104, second);
      const whileMoving = [cue(5, 105, 'wagon_set_out')];
      await publish(105, whileMoving, { moving: true });
      await publish(106, whileMoving);
      await publish(107, [cue(6, 103, 'wagon_set_out')]);
      expect(await heard()).toEqual(['brake_test', 'wagon_set_out', 'brake_test']);
      noErrors();
    } finally {
      await live.close();
    }
  } finally {
    await rm(directory, { recursive: true, force: true });
  }
});

async function observeRadio(page, selector, reply, clipSeconds) {
  await page.addInitScript(({ selector, reply, clipSeconds }) => {
    const start = AudioBufferSourceNode.prototype.start;
    window.radioStarts = [];
    AudioBufferSourceNode.prototype.start = function (...args) {
      // A signalled timetable also plays short movement sounds.
      if (clipSeconds && Math.abs(this.buffer.duration - clipSeconds) > 0.01) return start.apply(this, args);
      const caption = document.querySelector(selector);
      const began = this.context.currentTime;
      const call = { duration: this.buffer.duration };
      window.radioStarts.push(call);
      const observer = new MutationObserver(() => {
        if (caption.dataset.speaker === reply) {
          call.reply = this.context.currentTime - began;
          observer.disconnect();
        }
      });
      observer.observe(caption, { attributeFilter: ['data-speaker'] });
      this.addEventListener('ended', () => {
        observer.disconnect();
        call.ended = this.context.currentTime - began;
      });
      return start.apply(this, args);
    };
  }, { selector, reply, clipSeconds });
  return () => page.evaluate(() => window.radioStarts);
}

async function checkYardCall(page, context, { clip, drill, startButton, cue, selector, reply }) {
  const directory = await mkdtemp(join(tmpdir(), 'maryport-radio-'));
  const pickup = clip === 'wagon_pickup';
  let live;
  try {
    // Private recordings stay outside CI. Decode a five-second PCM clip in Chromium
    // with the reply deliberately earlier than the default four-second changeover.
    await writeFile(join(directory, `${clip}.reply_ms`), '2000\n');
    const { withVoice } = await buildRadioTV(directory, clip, 5 * 8000);
    live = await launchMaryport({ args: [drill], tickMs: 100 });
    const noErrors = expectNoBrowserErrors(page);
    const heard = await observeRadio(page, selector, reply);
    let frame = await live.state();
    await page.route('**/tv', route => route.fulfill({ path: withVoice, contentType: 'text/html' }));
    await page.route('**/api/state', route => route.fulfill({ json: frame }));
    const cab = await context.newPage();
    await visit(cab, `${live.origin}/cab`);
    await visit(page, `${live.origin}/tv`);
    await page.bringToFront();
    if (pickup) {
      expect(frame.maryport_r13).toBe(true);
      await expect(page.locator('#scenario-title')).toHaveText('Maryport R13');
      await expect(cab.locator('#scenario-title')).toHaveText('Maryport R13');
    }
    const sound = page.getByRole('button', { name: 'Layout sound' });
    await sound.click();
    await expect(sound).toHaveAttribute('aria-pressed', 'true');
    const geometry = await trackGeometry(page);
    const caption = page.locator(selector);
    await cab.getByRole('button', { name: startButton, exact: true }).click();

    // Feed live snapshots through the planned set-out and pickup. Hold the first
    // verified call so repeated TV polls see exactly the same event.
    let held, crawl, drawing;
    await expect.poll(async () => {
      const next = await live.state();
      if (next[cue]) held = next;
      else {
        frame = next;
        const { locomotives, wagon_pickup, wagon } = next.state.railway;
        const shunter = locomotives.find(train => train.id === 'shunter');
        if (wagon_pickup && !wagon_pickup.coupled && shunter.speed_mm_per_tick > 0) crawl ??= next;
        if (wagon?.attached_to === 'shunter' && shunter.active_route === 'siding-to-headshunt'
          && shunter.speed_mm_per_tick > 0) drawing ??= next;
      }
      return Boolean(held);
    }, { intervals: [60], timeout: 25000 }).toBe(true);
    await expect(caption).toBeHidden();
    expect(await heard()).toEqual([]);
    expect(held.state.railway.locomotives.find(train => train.id === 'shunter')).toMatchObject({
      block: 'headshunt', speed_mm_per_tick: 0, active_route: pickup ? null : 'siding-to-headshunt',
    });
    expect(held.state.leases.shunter.requested_speed_mm_per_tick).toBe(0);
    if (pickup) {
      expect(crawl).toBeDefined();
      expect(drawing).toBeDefined();
      expect(crawl.state.railway.occupancy['goods-siding']).toBe('wagon');
      expect(drawing.state.railway.occupancy['goods-siding']).toBe('shunter');
      expect(held.state.railway.wagon).toMatchObject({ attached_to: 'shunter', leading: false });
      expect(held.state.railway.occupancy).toMatchObject({ 'goods-siding': null, headshunt: 'shunter' });
      expect(held.pickup_call).toMatchObject({
        kind: 'wagon_pickup', locomotive: 'shunter', block: 'headshunt', tick: held.state.railway.tick,
      });
    }
    frame = held;
    await expect(caption).toBeVisible();
    await expect(caption).toHaveAttribute('data-speaker', 'nick');
    await expect(caption).toContainText('08317');
    await expect(caption).toContainText(pickup ? 'Wagon’s coupled.' : 'We’ve come apart.');
    await expect(caption).toContainText(pickup ? 'Derek' : 'John North');
    await expect(caption).toContainText(pickup
      ? 'Received. Shunter and wagon clear of the goods siding.' : 'Understood. Stay where you are.');
    await expect(caption).toHaveAttribute('data-speaker', reply);
    expect(await trackGeometry(page)).toEqual(geometry);
    if (pickup) await page.screenshot({ path: join(repository, 'target/displays/maryport-r13-pickup.png') });
    await expect.poll(async () => (await heard())[0]?.ended ?? 0, { timeout: 8000 }).toBeGreaterThan(4.5);
    await expect(caption).not.toHaveAttribute('data-speaker', /.+/);
    const [call] = await heard();
    expect(call.duration).toBeCloseTo(5);
    expect(call.reply).toBeGreaterThan(1.7);
    expect(call.reply).toBeLessThan(3.5);

    await expect.poll(async () => (await live.state()).status).toBe('complete');
    frame = await live.state();
    expect(frame[cue]).toEqual(held[cue]);
    await expect(page.locator('#tick')).toHaveText(String(frame.state.railway.tick));
    await expect(caption).toBeVisible();
    expect(await heard()).toHaveLength(1);

    // Each damaged snapshot announces a new ID, bypassing ordinary deduplication.
    const finished = frame;
    async function reject(damage, age = 0) {
      const next = structuredClone(finished);
      next.revision = frame.revision + 1;
      next[cue].id = next[cue].sequence = frame[cue].id + 1;
      next.state.railway.tick = frame.state.railway.tick + 1;
      next[cue].tick = next.state.railway.tick - age;
      damage?.(next.state);
      frame = next;
      await expect(page.locator('#tick')).toHaveText(String(frame.state.railway.tick));
      if (!age) await expect(caption).toBeHidden();
      expect(await heard()).toHaveLength(1);
    }
    if (pickup) {
      await reject(null, 4);
      await reject(({ railway }) => { railway.occupancy['goods-siding'] = 'shunter'; });
      await reject(({ railway }) => { delete railway.occupancy['goods-siding']; });
      await reject(({ railway }) => { railway.wagon = crawl.state.railway.wagon; });
      await reject(state => { state.detector_hold = { block: 'goods-siding', status: 'unknown' }; });
    } else {
      await reject(({ railway }) => { delete railway.locks['point:xo3-yard']; });
    }
    noErrors();

    const stock = await context.newPage();
    await visit(stock, `${live.origin}/tv`);
    await expect(stock.locator(selector)).toBeVisible();
    await expect(stock.locator('#captions-only')).toBeVisible();
    await expect(stock.locator('#layout-sound')).toBeHidden();
  } finally {
    await live?.close();
    await rm(directory, { recursive: true, force: true });
  }
}

test('TV reports separation once at standstill and follows the recorded reply time', async ({ page, context }) => {
  await checkYardCall(page, context, {
    clip: 'train_separation', drill: '--train-separation-drill', startButton: 'Start train-separation drill',
    cue: 'separation_call', selector: '#separation-caption', reply: 'john',
  });
});

test('R13 TV reports pickup once after the wagon clears the siding and the shunter stops', async ({ page, context }) => {
  await checkYardCall(page, context, {
    clip: 'wagon_pickup', drill: '--wagon-pickup', startButton: 'Start wagon pickup',
    cue: 'pickup_call', selector: '#pickup-caption', reply: 'derek',
  });
});

test('R13 holds 08317 through a failed brake test and accepts only fresh application and release', async ({ page: tv, context }) => {
  const directory = await mkdtemp(join(tmpdir(), 'maryport-brake-'));
  let live;
  try {
    // Use the private recording's slot with a distinctive test WAV. Sound is
    // advisory, so even playing the entire conversation must leave 08317 held.
    await writeFile(join(directory, 'brake_test.reply_ms'), '1800\n');
    const { withVoice } = await buildRadioTV(directory, 'brake_test', 5 * 8000);
    const heard = await observeRadio(tv, '#brake-caption', 'nick', 5);
    live = await launchMaryport({ args: ['--brake-test-drill'], tickMs: 150 });
    expect(await live.state()).toMatchObject({ maryport_r13: true, brake_test_drill: true });
    const cab = await context.newPage();
    const checkTV = expectNoBrowserErrors(tv);
    const checkCab = expectNoBrowserErrors(cab);
    await tv.setViewportSize({ width: 1600, height: 900 });
    await tv.route('**/tv', route => route.fulfill({ path: withVoice, contentType: 'text/html' }));
    await Promise.all([visit(tv, live.origin + '/tv'), visit(cab, live.origin + '/cab')]);
    await tv.bringToFront();
    await expect(tv.locator('#scenario-title')).toHaveText('Maryport R13');
    const status = tv.locator('#brake-status');
    const caption = tv.locator('#brake-caption');
    await expect(status).toHaveText('Waiting for coupling');
    await expect(caption).toBeHidden();
    await expect(tv.locator('#brake-steps [data-confirmed]')).toHaveCount(0);
    const geometry = await trackGeometry(tv);
    const sidebar = await sidebarGeometry(tv);
    const sound = tv.getByRole('button', { name: 'Layout sound' });
    await sound.click();
    await expect(sound).toHaveAttribute('aria-pressed', 'true');
    await cab.getByRole('button', { name: 'Start brake-test drill' }).click();
    await expect.poll(() => caption.getAttribute('data-speaker'), {
      intervals: [100], timeout: 25000,
    }).toBe('derek');
    await expect(caption).toBeVisible();
    await expect(caption).toContainText('Ready for the brake test?');
    await expect(caption).toContainText('Standing still. Ready for the test.');
    await expect(caption).toHaveAttribute('data-speaker', 'nick');
    await tv.screenshot({ path: join(repository, 'target/displays/r13-brake-test.png') });
    await expect.poll(async () => (await heard())[0]?.ended ?? 0, { timeout: 8000 }).toBeGreaterThan(4.5);
    const [call] = await heard();
    expect(call.reply).toBeGreaterThan(1.5);
    expect(call.reply).toBeLessThan(2.6);

    async function held(stage, text) {
      await expect(tv.locator('#brake-test')).toHaveAttribute('data-stage', stage);
      await expect(status).toHaveText(text);
      await expect(tv.locator('#brake-lock')).toContainText('XO3 locked');
      await expect(tv.locator('#pickup-caption')).toBeHidden();
      expect(await trackGeometry(tv)).toEqual(geometry);
      expect(await sidebarGeometry(tv)).toEqual(sidebar);
      const snapshot = await live.state();
      const { brake_test: proof, railway, leases } = snapshot.state;
      expect(proof).toMatchObject({ locomotive: 'shunter', stage });
      expect(railway.wagon_pickup).toMatchObject({ coupled: true });
      expect(railway.locomotives.find(train => train.id === 'shunter')).toMatchObject({
        block: 'goods-siding', active_route: 'shunt-to-siding', speed_mm_per_tick: 0,
      });
      expect(leases.shunter.requested_speed_mm_per_tick).toBe(0);
      for (const key of ['block:goods-siding', 'point:xo3-yard', 'block:headshunt']) {
        expect(railway.locks[key]).toMatchObject({ locomotive: 'shunter', route: 'shunt-to-siding' });
      }
      expect(snapshot.pickup_call).toBeUndefined();
      return proof;
    }

    const first = await held('awaiting_application', 'Awaiting application');
    await expect(tv.locator('#brake-steps [data-confirmed]')).toHaveText(['Coupled']);
    // Damage only the observer's copy. The TV must drop the lock claim and
    // crew caption if a status update loses evidence of the yard turnout.
    const damaged = await live.state();
    delete damaged.state.railway.locks['point:xo3-yard'];
    damaged.revision++;
    await tv.route('**/api/state', route => route.fulfill({ json: damaged }));
    await expect(status).toHaveText('Feedback unavailable');
    await expect(tv.locator('#brake-lock')).not.toContainText('XO3 locked');
    await expect(caption).toBeHidden();
    await tv.unroute('**/api/state');
    await expect(status).toHaveText('Awaiting application');
    await expect(cab.locator('#brake-controls')).toBeVisible();
    await cab.locator('#brake-apply').click();
    const applied = await held('awaiting_release', 'Awaiting release');
    await expect(tv.locator('#brake-steps [data-confirmed]')).toHaveText(['Coupled', 'Applied']);
    expect(applied.sample_id).toBeGreaterThan(first.sample_id);
    await cab.locator('#brake-stale').click();
    await expect(cab.locator('#live-feedback')).toContainText('Stale brake feedback');
    expect(await held('awaiting_release', 'Awaiting release')).toEqual(applied);
    await cab.locator('#brake-fail').click();
    await held('failed', 'Brake test failed');
    await expect(cab.locator('#brake-retry')).toBeEnabled();
    await cab.screenshot({ path: join(repository, 'target/displays/r13-brake-failed-cab.png'), fullPage: true });
    await cab.locator('#brake-retry').click();
    const retry = await held('awaiting_application', 'Awaiting application');
    expect(retry.test_id).not.toBe(first.test_id);
    await cab.locator('#brake-apply').click();
    await held('awaiting_release', 'Awaiting release');
    await cab.locator('#brake-release').click();
    await expect(status).toHaveText('Brake test passed');
    await expect(tv.locator('#brake-steps [data-confirmed]')).toHaveText(['Coupled', 'Applied', 'Released']);
    await expect(tv.locator('#pickup-caption')).toBeVisible({ timeout: 8000 });
    const final = await live.state();
    expect(final.state.brake_test.stage).toBe('passed');
    expect(final.state.railway.occupancy['goods-siding']).toBeNull();
    expect(final.pickup_call.kind).toBe('wagon_pickup');
    expect(await heard()).toHaveLength(1);
    expect(await trackGeometry(tv)).toEqual(geometry);
    expect(await sidebarGeometry(tv)).toEqual(sidebar);
    checkTV();
    checkCab();
  } finally {
    await live?.close();
    await rm(directory, { recursive: true, force: true });
  }
});

test('R13 recoupling needs a new brake pass and a separate cab acknowledgement', async ({ page: tv, context }) => {
  const directory = await mkdtemp(join(tmpdir(), 'maryport-retest-'));
  let live;
  try {
    // Distinct lengths prove which recording plays when the crew recouples
    // during the earlier separation call. No private voices are needed in CI.
    await writeRadioClip(directory, 'train_separation', 8 * 8000);
    await writeFile(join(directory, 'brake_test.reply_ms'), '1800\n');
    const { withVoice } = await buildRadioTV(directory, 'brake_test', 5 * 8000);
    const heard = await observeRadio(tv, '#brake-caption', 'nick', 5);
    live = await launchMaryport({ args: ['--brake-retest-drill'], tickMs: 130 });
    const cab = await context.newPage();
    const checkTV = expectNoBrowserErrors(tv);
    const checkCab = expectNoBrowserErrors(cab);
    await tv.setViewportSize({ width: 1600, height: 900 });
    await tv.route('**/tv', route => route.fulfill({ path: withVoice, contentType: 'text/html' }));
    await Promise.all([visit(tv, live.origin + '/tv'), visit(cab, live.origin + '/cab')]);
    await tv.bringToFront();
    await expect(tv.locator('#scenario-title')).toHaveText('Maryport R13');
    const status = tv.locator('#brake-status');
    const steps = tv.locator('#brake-steps [data-confirmed]');
    const caption = tv.locator('#brake-caption');
    const ack = cab.locator('#live-acknowledge-separation-recovery');
    const sound = tv.getByRole('button', { name: 'Layout sound' });
    await sound.click();
    await expect(sound).toHaveAttribute('aria-pressed', 'true');
    await expect(status).toHaveText('Waiting for recoupling');
    const map = await trackGeometry(tv);
    const sidebar = await sidebarGeometry(tv);

    await cab.getByRole('button', { name: 'Start brake-retest drill' }).click();
    await expect(tv.locator('#separation-caption')).toBeVisible({ timeout: 24000 });
    await expect(cab.locator('#live-restore-siding-feedback')).toBeEnabled();
    const split = await live.state();
    expect(split).toMatchObject({ maryport_r13: true, brake_retest_drill: true, separation_recovery_drill: true });
    expect(split.state.brake_test).toBeUndefined();
    expect(split.retest_call).toBeUndefined();
    async function visibleInstruction(message) {
      const detail = tv.locator('#separation-detail');
      await expect(detail).toBeVisible();
      await expect(detail).toHaveText(message);
      const overflow = await tv.locator('.tv-status').evaluate(panel =>
        Math.max(panel.scrollHeight - panel.clientHeight, panel.scrollWidth - panel.clientWidth));
      expect(overflow, 'The TV must show the whole recovery alert without scrolling').toBeLessThanOrEqual(1);
    }
    await visibleInstruction('Restore siding feedback.');
    await expect(steps).toHaveCount(0);
    await expect(ack).toBeDisabled();
    await cab.locator('#live-restore-siding-feedback').click();
    await cab.locator('#live-confirm-separation-contact').click();
    await expect(cab.locator('#live-recouple-separated-wagon')).toBeEnabled();
    await expect(caption).toBeHidden();
    expect(await heard()).toEqual([]);
    await cab.locator('#live-recouple-separated-wagon').click();
    await expect(caption).toHaveAttribute('data-speaker', 'derek');
    await expect(caption).toBeVisible();
    await expect(caption).toContainText('Ready for the brake test?');
    await expect(caption).toContainText('Standing still. Ready for the test.');
    await expect(tv.locator('#separation-caption')).toBeHidden();
    await expect(steps).toHaveText(['Recoupled']);
    await expect(caption).toHaveAttribute('data-speaker', 'nick');
    await tv.screenshot({ path: join(repository, 'target/displays/r13-brake-retest.png') });

    // Full HD TV during the actual hold. The canvas must redraw at native
    // resolution and leave the instructions and the entire track in view.
    await tv.setViewportSize({ width: 1920, height: 1080 });
    await expect.poll(() => tv.locator('#diagram').evaluate(canvas => {
      const rect = canvas.getBoundingClientRect();
      return canvas.width === Math.round(rect.width * devicePixelRatio)
        && canvas.height === Math.round(rect.height * devicePixelRatio)
        && rect.bottom <= innerHeight && rect.top >= 0;
    })).toBe(true);
    const hd = await trackGeometry(tv);
    expect(hd.overflow).toBe(0);
    expect(hd.width).toBeGreaterThan(map.width);
    expect(hd.height).toBeGreaterThan(map.height);
    await visibleInstruction('Apply the brakes.');
    await expect(tv.locator('#brake-lock')).toContainText('XO3 locked');
    await tv.screenshot({ path: join(repository, 'target/displays/r13-brake-retest-1080p.png') });
    await tv.setViewportSize({ width: 1600, height: 900 });
    await expect.poll(() => trackGeometry(tv)).toEqual(map);

    async function held(stage, label) {
      await expect(status).toHaveText(label);
      await visibleInstruction({
        awaiting_application: 'Apply the brakes.',
        awaiting_release: 'Release the brakes.',
        failed: 'Retry the brake test.',
        passed: 'Acknowledge recovery in the cab.',
      }[stage]);
      await expect(tv.locator('#brake-lock')).toContainText('XO3 locked');
      await expect(ack).toBeVisible();
      if (stage === 'passed') await expect(ack).toBeEnabled();
      else await expect(ack).toBeDisabled();
      expect(await trackGeometry(tv)).toEqual(map);
      expect(await sidebarGeometry(tv)).toEqual(sidebar);
      const { state } = await live.state();
      expect(state.brake_test).toMatchObject({ stage, retest: true, withdrawn: false });
      expect(state.separation_recovery).toMatchObject({ recoupled: true, fresh_occupied: true });
      expect(state.leases.shunter.requested_speed_mm_per_tick).toBe(0);
      expect(state.railway.locomotives.find(train => train.id === 'shunter')).toMatchObject({
        block: 'headshunt', active_route: 'siding-to-headshunt', speed_mm_per_tick: 0,
      });
      for (const key of ['block:goods-siding', 'point:xo3-yard', 'block:headshunt']) {
        expect(state.railway.locks[key]).toMatchObject({ locomotive: 'shunter', route: 'siding-to-headshunt' });
      }
      return state.brake_test;
    }

    const first = await held('awaiting_application', 'Brake retest required');
    expect((await live.state()).retest_call).toMatchObject({
      kind: 'brake_test', block: 'headshunt', locomotive: 'shunter', sequence: first.test_id, tick: first.started_tick,
    });
    await expect.poll(async () => (await heard())[0]?.ended ?? 0, { timeout: 8000 }).toBeGreaterThan(4.5);
    const [call] = await heard();
    expect(call.reply).toBeGreaterThan(1.5);
    expect(call.reply).toBeLessThan(2.6);
    await cab.locator('#brake-apply').click();
    const applied = await held('awaiting_release', 'Awaiting release');
    await expect(steps).toHaveText(['Recoupled', 'Applied']);
    await cab.locator('#brake-stale').click();
    await expect(cab.locator('#live-feedback')).toContainText('Stale brake feedback');
    expect(await held('awaiting_release', 'Awaiting release')).toEqual(applied);
    await cab.locator('#brake-fail').click();
    await held('failed', 'Brake retest failed');
    await expect(caption).toBeHidden();
    await cab.locator('#brake-retry').click();
    const retry = await held('awaiting_application', 'Brake retest required');
    expect(retry.test_id).not.toBe(first.test_id);
    await expect(caption).toBeHidden();
    await cab.locator('#brake-apply').click();
    await held('awaiting_release', 'Awaiting release');
    await cab.locator('#brake-release').click();
    await held('passed', 'Brake retest passed');
    await expect(steps).toHaveText(['Recoupled', 'Applied', 'Released']);
    await expect(tv.locator('#brake-steps [aria-current]')).toHaveText('Acknowledged');
    await cab.screenshot({ path: join(repository, 'target/displays/r13-retest-awaiting-ack.png'), fullPage: true });

    // Replace only the cab's copy with the shape of a consumed pickup pass.
    // Without retest proof, a valid recovery and a green result are insufficient.
    const damaged = await live.state();
    delete damaged.state.brake_test.retest;
    damaged.state.brake_test.withdrawn = true;
    damaged.revision++;
    await cab.route('**/api/state', route => route.fulfill({ json: damaged }));
    await expect(cab.locator('#brake-status')).toHaveText('Feedback unavailable');
    await expect(ack).toBeDisabled();
    await cab.unroute('**/api/state');
    await expect(ack).toBeEnabled();
    const [request] = await Promise.all([
      cab.waitForRequest(req => req.url().endsWith('/api/cab') && req.method() === 'POST'),
      ack.click(),
    ]);
    expect(request.postDataJSON()).toMatchObject({ action: 'acknowledge_brake_retest', test_id: retry.test_id });
    await expect(steps).toHaveText(['Recoupled', 'Applied', 'Released', 'Acknowledged']);
    await expect(tv.locator('#brake-lock')).toHaveText('Siding clear');
    await expect(cab.locator('#live-recording')).toBeVisible();
    const final = await live.state();
    expect(final.status).toBe('complete');
    expect(final.state.railway.occupancy['goods-siding']).toBeNull();
    expect(final.state.railway.locks).toEqual({});
    expect(await heard()).toHaveLength(1);
    expect(await trackGeometry(tv)).toEqual(map);
    expect(await sidebarGeometry(tv)).toEqual(sidebar);
    checkTV();
    checkCab();
  } finally {
    await live?.close();
    await rm(directory, { recursive: true, force: true });
  }
});

// Capture the same stopped consist at Full HD, UHD, and UHD with 200% display scaling.
async function captureRestartTV(tv, name, width, height) {
  await expect(tv.locator('#separation-headline')).toHaveText('Recovery required');
  await expect(tv.locator('#separation-detail')).toHaveText('Restore siding feedback.');
  await expect(tv.locator('#brake-status')).toHaveText('Retest interrupted');
  await expect(tv.locator('#retest-proof')).toContainText('Standstill verified');
  await expect(tv.locator('#retest-proof')).toContainText('Fresh Occupied required');
  await expect(tv.locator('#brake-lock')).toContainText('XO3 locked');
  await expect(tv.locator('#brake-caption')).toBeHidden();
  await expect.poll(() => tv.locator('#diagram').evaluate(canvas => {
    const rect = canvas.getBoundingClientRect();
    return canvas.width === Math.round(rect.width * devicePixelRatio)
      && canvas.height === Math.round(rect.height * devicePixelRatio)
      && rect.top >= 0 && rect.bottom <= innerHeight;
  })).toBe(true);
  for (const selector of ['#separation-status', '#brake-test', '#locks', '#retest-proof']) {
    await expect(tv.locator(selector)).toBeInViewport({ ratio: 1 });
  }
  const geometry = await trackGeometry(tv);
  expect(geometry.overflow).toBe(0);
  // Guard against the old fixed desktop width leaving a small panel in the middle of a UHD TV.
  expect(geometry.width).toBeGreaterThan(tv.viewportSize().width * .65);
  const image = await tv.screenshot({ path: join(repository, 'target/displays/r13-retest-restart-' + name + '.png') });
  // PNG IHDR dimensions are physical pixels even on a scaled display.
  expect([image.readUInt32BE(16), image.readUInt32BE(20)]).toEqual([width, height]);
}

test('R13 restarts under lock between a brake retest pass and cab acknowledgement', async ({ page: tv, context, browser }) => {
  const directory = await mkdtemp(join(tmpdir(), 'maryport-retest-restart-'));
  const options = { args: ['--brake-retest-drill'], checkpoint: join(directory, 'hold.json'), tickMs: 50 };
  const hd = { width: 1920, height: 1080 };
  let live;
  try {
    const cab = await context.newPage();
    const checkCab = expectNoBrowserErrors(cab);
    const checkTV = expectNoBrowserErrors(tv);
    const { withVoice } = await buildRadioTV(directory, 'brake_test', 5 * 8000);
    const heard = await observeRadio(tv, '#brake-caption', 'nick', 5);
    await tv.route('**/tv', route => route.fulfill({ path: withVoice, contentType: 'text/html' }));
    await tv.setViewportSize(hd);
    const ack = cab.locator('#live-acknowledge-separation-recovery');
    const restore = cab.locator('#live-restore-siding-feedback');
    const retry = cab.locator('#brake-retry');
    async function openDrill(settings) {
      live = await launchMaryport(settings);
      await Promise.all([visit(cab, live.origin + '/cab'), visit(tv, live.origin + '/tv')]);
      await tv.bringToFront();
      const sound = tv.getByRole('button', { name: 'Layout sound' });
      await sound.click();
      await expect(sound).toHaveAttribute('aria-pressed', 'true');
    }

    await openDrill(options);
    await cab.getByRole('button', { name: 'Start brake-retest drill' }).click();
    await expect(restore).toBeEnabled({ timeout: 14000 });
    // At 50 ms per tick a moving passenger can advance the simulation
    // beyond the two-tick radio window between TV polls. Recouple with
    // both trains stationary. Keep the live cue and its freshness rules.
    await expect.poll(async () => {
      const trains = (await live.state()).state.railway.locomotives;
      return trains.find(train => train.id === 'passenger');
    }).toMatchObject({ block: 'down-platform', active_route: null, speed_mm_per_tick: 0 });
    await restore.click();
    await cab.locator('#live-confirm-separation-contact').click();
    await cab.locator('#live-recouple-separated-wagon').click();
    await expect.poll(heard).toHaveLength(1);
    await cab.locator('#brake-apply').click();
    await cab.locator('#brake-release').click();
    await expect(ack).toBeEnabled();
    const before = await live.state();
    expect(before.state.brake_test).toMatchObject({ stage: 'passed', retest: true, withdrawn: false });
    expect((await stat(options.checkpoint)).size).toBeGreaterThan(0);

    // Reopen the committed checkpoint in a fresh controller process.
    await live.close();
    await openDrill({ ...options, recover: true });
    await expect(restore).toBeEnabled();
    await expect(retry).toBeDisabled();
    const restarted = await live.state();
    expect(restarted.run_id).not.toBe(before.run_id);

    async function held(stage, fresh) {
      await expect(tv.locator('#separation-headline')).toHaveText('Recovery required');
      await expect(tv.locator('#separation-headline')).toBeVisible();
      await expect(tv.locator('#retest-proof')).toContainText(fresh ? 'Fresh Occupied received' : 'Fresh Occupied required');
      await expect(tv.locator('#brake-caption')).toBeHidden();
      if (stage === 'passed') await expect(ack).toBeEnabled();
      else await expect(ack).toBeDisabled();
      const { state, retest_call } = await live.state();
      expect(retest_call).toBeUndefined();
      expect(state.recovery_required).toBe(true);
      expect(state.brake_test).toMatchObject({ stage, retest: true, withdrawn: false });
      expect(state.separation_recovery).toMatchObject({
        recoupled: true, standstill_verified: true, fresh_occupied: fresh,
      });
      expect(state.leases.shunter.requested_speed_mm_per_tick).toBe(0);
      expect(state.railway.locomotives.find(t => t.id === 'shunter')).toMatchObject({
        block: 'headshunt', active_route: 'siding-to-headshunt', position_mm: 140, speed_mm_per_tick: 0,
      });
      for (const key of ['block:goods-siding', 'point:xo3-yard', 'block:headshunt']) {
        expect(before.state.railway.locks[key]).toMatchObject({ locomotive: 'shunter', route: 'siding-to-headshunt' });
        expect(state.railway.locks[key]).toEqual(before.state.railway.locks[key]);
      }
      return state.brake_test.test_id;
    }

    await held('interrupted', false);
    await captureRestartTV(tv, '1080p', 1920, 1080);
    await tv.setViewportSize({ width: 3840, height: 2160 });
    await captureRestartTV(tv, '4k', 3840, 2160);
    const map = await trackGeometry(tv);
    const scaled = await browser.newPage({ viewport: hd, deviceScaleFactor: 2 });
    try {
      await visit(scaled, live.origin + '/tv');
      await captureRestartTV(scaled, '4k-scaled', 3840, 2160);
    } finally {
      await closePage(scaled);
    }

    await cab.locator('#live-test-stale-siding-feedback').click();
    await expect(cab.locator('#live-feedback')).toContainText('Stale siding feedback rejected');
    await held('interrupted', false);
    await expect(retry).toBeDisabled();
    await restore.click();
    await expect(retry).toBeEnabled();
    await held('interrupted', true);
    await retry.click();
    await expect(cab.locator('#brake-apply')).toBeEnabled();
    const testId = await held('awaiting_application', true);
    expect(testId).not.toBe(before.state.brake_test.test_id);
    await cab.locator('#brake-apply').click();
    await cab.locator('#brake-stale').click();
    await expect(cab.locator('#live-feedback')).toContainText('Stale brake feedback');
    await held('awaiting_release', true);
    await cab.locator('#brake-release').click();
    await expect(tv.locator('#brake-status')).toHaveText('Brake retest passed');
    expect(await held('passed', true)).toBe(testId);
    await expect(tv.locator('#separation-detail')).toHaveText('Acknowledge recovery in the cab.');
    expect(await trackGeometry(tv)).toEqual(map);
    await tv.screenshot({ path: join(repository, 'target/displays/r13-retest-restart-passed-4k.png') });
    const [request] = await Promise.all([
      cab.waitForRequest(req => req.url().endsWith('/api/cab') && req.method() === 'POST'),
      ack.click(),
    ]);
    expect(request.postDataJSON()).toMatchObject({ action: 'acknowledge_brake_retest', test_id: testId });
    await expect(tv.locator('#separation-status')).toBeHidden();
    await expect(tv.locator('#retest-proof')).toBeHidden();
    await expect(tv.locator('#brake-lock')).toHaveText('Siding clear');
    await expect(cab.locator('#live-recording')).toBeVisible();
    const final = await live.state();
    expect(final.status).toBe('complete');
    expect(final.state.railway.locks).toEqual({});
    await expect(stat(options.checkpoint)).rejects.toMatchObject({ code: 'ENOENT' });
    expect(await heard()).toEqual([]);
    checkTV();
    checkCab();
  } finally {
    await live?.close();
    await rm(directory, { recursive: true, force: true });
  }
});

test('live TV keeps track geometry through tick growth and connection loss', async ({ page }) => {
  const live = await launchMaryport({
    args: ['--layout-effects', '--locomotive-cab', 'class-37'],
    operator: true,
  });
  try {
    const noErrors = expectNoBrowserErrors(page);
    const base = await live.state();
    let tick = 99;
    let online = true;
    const connected = page.locator('#mode-status');
    const clock = page.locator('#tick');
    const conditions = page.locator('#layout-conditions');

    // Shape-correct controller snapshots exercise the actual renderer at the
    // critical tick without waiting for the full timetable at every size.
    await page.route('**/api/state', route => {
      if (!online) return route.abort();
      const dawn = tick === 99;
      return route.fulfill({ json: {
        ...base,
        status: 'running',
        revision: tick,
        state: { ...base.state, railway: { ...base.state.railway, tick } },
        layout_effects: {
          ...base.layout_effects,
          minute_of_day: dawn ? 270 : 90,
          lighting: dawn ? 'dawn' : 'night',
          weather: dawn ? 'fog' : 'clear',
        },
      } });
    });
    await visit(page, `${live.origin}/tv`);
    await expect(page.getByRole('button', { name: 'Pair phone' })).toBeVisible();
    await expect(page.locator('#replay-controls')).toBeHidden();
    await expect(page.locator('#cab-panel')).toBeHidden();

    for (const width of [526, 918, 282, 390, 1131, 1280, 1920]) {
      await test.step(`${width} px with classic scrollbars`, async () => {
        await page.setViewportSize({ width, height: 720 });
        tick = 99;
        await expect(clock).toHaveText('99');
        await expect(conditions).toHaveText('Dawn · Fog');
        const before = await trackGeometry(page);
        const diagram = page.locator('#diagram');
        const dawn = await diagram.evaluate(canvas => canvas.toDataURL());
        expect(before.width).toBeGreaterThan(0);
        expect(before.height).toBeGreaterThan(0);
        expect(before.overflow).toBe(0);

        tick = 100;
        await expect(clock).toHaveText('100');
        await expect(conditions).toHaveText('Night · Clear');
        expect(await trackGeometry(page)).toEqual(before);
        // Geometry, routes and trains are unchanged. Only the clock and conditions changed.
        expect.soft(await diagram.evaluate((canvas, image) => canvas.toDataURL() === image, dawn)).toBe(true);

        online = false;
        await expect(connected).toHaveText('Connection lost');
        await expect(conditions).toContainText('Last received');
        expect(await trackGeometry(page)).toEqual(before);

        online = true;
        await expect(connected).toHaveText('Live simulation');
        await expect(conditions).toHaveText('Night · Clear');
        expect(await trackGeometry(page)).toEqual(before);
      });
    }
    await page.getByRole('button', { name: 'Fullscreen', exact: true }).click();
    const exitFullscreen = page.getByRole('button', { name: 'Exit fullscreen', exact: true });
    await expect(exitFullscreen).toBeVisible();
    await exitFullscreen.click();
    await expect(page.getByRole('button', { name: 'Fullscreen', exact: true })).toBeVisible();
    noErrors();
  } finally {
    await live.close();
  }
});

test('live TV keeps the right column fixed through signal proof loss and emergency alerts', async ({ page, context }) => {
  const live = await launchMaryport({
    args: ['--locomotive-cab', 'class-37'],
    operator: true,
    tickMs: 250,
  });
  try {
    const noErrors = expectNoBrowserErrors(page);
    const routeSignal = state => state.state.route_signals.find(signal => signal.id === 'up-lift-out');
    const ready = await live.state();
    const cab = await context.newPage();
    await visit(cab, `${live.origin}/cab`);
    await cab.getByRole('button', { name: 'Start signal protection drill' }).click();
    let running, held, stopped;
    await expect.poll(async () => {
      running = await live.state();
      return routeSignal(running).aspect;
    }).toBe('green');
    await expect.poll(async () => {
      held = await live.state();
      return routeSignal(held).proof;
    }, { timeout: 15000 }).toBe('feedback_lost');
    await cab.getByRole('button', { name: 'Emergency stop', exact: true }).click();
    await expect.poll(async () => {
      stopped = await live.state();
      return stopped.state.emergency_stop;
    }).toBe('standstill_verified');

    // Replay actual controller snapshots at each TV size, exercising the real
    // renderer without clock or browser timing affecting the layout comparison.
    let frame = ready;
    await page.route('**/api/state', route => route.fulfill({ json: frame }));
    await visit(page, `${live.origin}/tv`);
    const tick = page.locator('#tick');
    const signal = page.locator('[data-signal="up-lift-out"]');
    const proof = signal.locator('small');
    const alert = page.getByRole('alert').filter({ hasText: 'Emergency stop active' });
    for (const [width, height] of [[918, 720], [1280, 720], [1920, 1080]]) {
      await test.step(`${width}×${height}`, async () => {
        await page.setViewportSize({ width, height });
        frame = ready;
        await expect(tick).toHaveText(String(ready.state.railway.tick));
        await expect(signal).toHaveAttribute('data-aspect', 'red');
        const geometry = await sidebarGeometry(page);

        frame = running;
        await expect(signal).toHaveAttribute('data-aspect', 'green');
        expect(await sidebarGeometry(page)).toEqual(geometry);

        frame = held;
        await expect(signal).toHaveAttribute('data-hold', '');
        await expect(proof).toContainText('Proof lost');
        await expect(page.locator('#locks')).toContainText('Up lift-out');
        expect(await sidebarGeometry(page)).toEqual(geometry);

        frame = stopped;
        await expect(alert).toContainText('Standstill verified. Route locks held.');
        expect(await sidebarGeometry(page)).toEqual(geometry);
        if (width === 1280) expect(geometry.locks.y + geometry.locks.height).toBeLessThan(height);
      });
    }

    await page.setViewportSize({ width: 1280, height: 720 });
    const side = page.getByRole('complementary', { name: 'Railway status' });
    await side.focus();
    await side.press('End');
    await expect.poll(() => side.evaluate(element => element.scrollTop)).toBeGreaterThan(0);
    await side.press('Home');
    await expect.poll(() => side.evaluate(element => element.scrollTop)).toBe(0);
    await proof.focus();
    await proof.press('End');
    await expect.poll(() => proof.evaluate(element => element.scrollTop)).toBeGreaterThan(0);
    frame = held;
    await expect(alert).toBeHidden();
    await expect(proof).toBeFocused();
    noErrors();
  } finally {
    await live.close();
  }
});

test('TV shows an emergency stop under locks and stays read-only', async ({ page, context }) => {
  const live = await launchMaryport({ args: ['--signalled-timetable'] });
  try {
    const noErrors = expectNoBrowserErrors(page);
    const commands = [];
    page.on('request', request => {
      if (request.method() !== 'GET') commands.push(request.method());
    });
    const cab = await context.newPage();
    await visit(page, `${live.origin}/tv`);
    await visit(cab, `${live.origin}/cab`);
    await cab.getByRole('button', { name: 'Start signalled timetable' }).click();
    const alert = page.getByRole('alert').filter({ hasText: 'Emergency stop active' });
    await expect(alert).toBeHidden();
    await expect.poll(async () => (await live.state()).state.railway.locomotives.some(train => train.speed_mm_per_tick > 0)).toBe(true);
    const before = await live.state();
    expect(Object.keys(before.state.railway.locks)).not.toEqual([]);

    await cab.getByRole('button', { name: 'Emergency stop', exact: true }).click();
    await expect(alert).toBeVisible();
    await expect(alert).toContainText('Standstill verified. Route locks held.');
    await expect(page.getByRole('button', { name: 'Reset emergency stop' })).toBeHidden();
    await expect(page.locator('#cab-panel')).toBeHidden();
    const stopped = await live.state();
    expect(stopped.state.railway.locks).toEqual(before.state.railway.locks);
    expect(stopped.state.railway.locomotives.every(train => train.speed_mm_per_tick === 0)).toBe(true);

    await cab.getByRole('button', { name: 'Reset emergency stop' }).click();
    await expect(alert).toBeHidden();
    expect(commands).toEqual([]);
    noErrors();
  } finally {
    await live.close();
  }
});
