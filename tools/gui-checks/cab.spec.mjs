import { expect, test as base, visit, closePage, closeContext } from './coverage-fixture.mjs';
import { launchMaryport } from './support.mjs';

const test = base.extend({
  startCab: async ({}, use) => {
    const servers = [];
    try {
      await use(async options => {
        const server = await launchMaryport(options);
        servers.push(server);
        return server;
      });
    } finally {
      await Promise.all(servers.map(server => server.close()));
    }
  },
});

function train(snapshot, id) {
  return snapshot.state.railway.locomotives.find(locomotive => locomotive.id === id);
}

function routeLocks(snapshot, id) {
  return Object.fromEntries(Object.entries(snapshot.state.railway.locks)
    .filter(([, lock]) => lock.locomotive === id));
}

async function command(page, action, control, expected) {
  const pending = page.waitForResponse(response => response.url().endsWith('/api/cab')
    && response.request().method() === 'POST'
    && response.request().postDataJSON()?.action === action);
  await page.locator(control).click();
  const response = await pending;
  expect(response.status()).toBe(200);
  const result = await response.json();
  if (expected !== undefined) expect(result.outcome).toBe(expected);
  return { result, request: response.request() };
}

async function setRange(page, selector, demand) {
  const input = page.locator(selector);
  await expect(input).toBeEnabled();
  await input.evaluate((element, value) => {
    element.valueAsNumber = value;
    element.dispatchEvent(new Event('input', { bubbles: true }));
  }, demand);
}

test('a paired phone takes over and hands back a moving shunter under its route locks', async ({ page: tv, browser, startCab }) => {
  const server = await startCab({ args: ['--locomotive-cab', 'class-37'], operator: true, tickMs: 450 });
  const mobile = await browser.newContext({ viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true });
  try {
    const anonymous = await mobile.newPage();
    await Promise.all([visit(tv, server.origin + '/tv'), visit(anonymous, server.operatorOrigin + '/cab')]);
    await expect(anonymous.locator('#operator-pairing')).toBeVisible();
    await expect(anonymous.locator('#live-start')).toBeDisabled();
    await expect(anonymous.locator('#live-owner')).toHaveText('Observer access');
    await closePage(anonymous);

    await tv.locator('#operator-pair').click();
    await expect(tv.locator('#operator-qr')).toBeVisible();
    const invite = await tv.locator('#operator-pair-link').getAttribute('href');
    const phone = await mobile.newPage();
    const join = phone.waitForResponse(response => response.url().endsWith('/api/operator/join')
      && response.request().method() === 'POST');
    await visit(phone, invite);
    expect((await join).status()).toBe(200);
    await expect(phone.locator('#operator-pairing')).toBeHidden();
    expect(new URL(phone.url()).hash).toBe('');
    await phone.locator('#operator-train').selectOption('shunter');
    await expect(phone.locator('#locomotive-desk')).toBeHidden();
    expect(await phone.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true);

    await command(phone, 'start', '#live-start', 'applied');
    await expect.poll(async () => {
      const snapshot = await server.state();
      const shunter = train(snapshot, 'shunter');
      return shunter.active_route === 'shunt-to-siding'
        && shunter.speed_mm_per_tick > 0 && train(snapshot, 'passenger').speed_mm_per_tick > 0;
    }, { timeout: 16_000 }).toBe(true);
    const { result: acquired, request } = await command(phone, 'acquire', '#live-acquire', 'acquired');
    expect(Boolean(request.headers()['x-maryport-phone'])).toBe(true);
    expect(request.headers()['x-maryport-locomotive']).toBe('shunter');
    expect(acquired.snapshot.state.leases.shunter.owner).toBe('manual');
    expect(train(acquired.snapshot, 'shunter').speed_mm_per_tick).toBeGreaterThan(0);
    const held = routeLocks(acquired.snapshot, 'shunter');
    expect(Object.keys(held)).toEqual(expect.arrayContaining(['block:goods-siding']));
    await expect(phone.locator('#operator-train')).toBeDisabled();
    const shunterOwner = tv.locator('#operator-services [data-train="shunter"] [data-owner]');
    await expect(shunterOwner).toHaveText('Manual cab');

    await setRange(phone, '#live-speed', 12);
    const { result: changed } = await command(phone, 'speed', '#live-apply-speed', 'applied');
    expect(changed.snapshot.state.leases.shunter.requested_speed_mm_per_tick).toBeGreaterThan(0);
    expect(routeLocks(changed.snapshot, 'shunter')).toEqual(held);
    const { result: released } = await command(phone, 'release', '#live-release', 'released');
    expect(train(released.snapshot, 'shunter').speed_mm_per_tick).toBeGreaterThan(0);
    expect(routeLocks(released.snapshot, 'shunter')).toEqual(held);
    expect(released.snapshot.state.leases.shunter.owner).toBe('automation');
    await expect(shunterOwner).toHaveText('Automation');
    await expect(phone.locator('#operator-train')).toBeEnabled();
  } finally {
    await closeContext(mobile);
  }
});

async function sendLanguage(page) {
  // A genuine tick can invalidate a draft between the latest poll and the click.
  // Resubmit only when the cab explicitly reports that stale context.
  for (let attempt = 0; attempt < 4; attempt += 1) {
    const submission = await command(page, 'language_command', '#language-submit');
    if (submission.result.language.outcome.type !== 'stale_context') return submission;
    await expect(page.locator('#language-outcome')).toContainText('Review and send again.');
  }
  throw new Error('Four consecutive language requests had stale context');
}

test('typed ambiguity refuses movement and speech needs a reviewed transcript before submission', async ({ page, startCab }) => {
  const server = await startCab({ args: ['--live-language'], tickMs: 500 });
  await page.addInitScript(() => {
    // Mock only the operating system's speech recognizer. The page and Rust endpoint are real.
    window.speechStarts = [];
    window.SpeechRecognition = class {
      static async available() { return 'available'; }

      processLocally = false;

      start() {
        window.speechStarts.push({ lang: this.lang, processLocally: this.processLocally });
        queueMicrotask(() => {
          const result = Object.assign([{ transcript: 'Send passenger via Up main' }], { isFinal: true });
          this.onresult({ results: [result] });
          this.onend();
        });
      }
    };
  });
  const requests = [];
  page.on('request', request => {
    if (request.url().endsWith('/api/cab') && request.method() === 'POST') {
      const body = request.postDataJSON();
      if (body.action === 'language_command') requests.push(body);
    }
  });
  await visit(page, server.origin + '/cab');
  const draft = page.locator('#language-text');
  await expect(draft).toBeEditable();
  await expect(page.locator('#language-submit')).toBeDisabled();

  await command(page, 'start', '#live-start', 'applied');
  await draft.fill('Send passenger via Up main or Down main');
  const typed = await sendLanguage(page);
  expect(typed.request.postDataJSON().source).toBe('text');
  expect(typed.result.language.outcome.type).toBe('ambiguous');
  await expect(page.locator('#language-outcome')).toContainText('Name one train and one route.');
  expect(train(typed.result.snapshot, 'passenger').active_route).toBeNull();

  const previousRequests = requests.length;
  await page.locator('#language-microphone').click();
  await expect(draft).toHaveValue('Send passenger via Up main');
  await expect(draft).toBeEditable();
  await expect(page.locator('#language-voice-status')).toContainText('Review or edit the transcript');
  expect(await page.evaluate(() => window.speechStarts)).toEqual([{ lang: 'en-GB', processLocally: true }]);
  await draft.fill('Please, send passenger via Up main.');
  await expect.poll(async () => train(await server.state(), 'shunter').active_route, { timeout: 12_000 })
    .toBe('shunt-to-siding');
  expect(requests).toHaveLength(previousRequests);

  const spoken = await sendLanguage(page);
  expect(spoken.request.postDataJSON()).toMatchObject({ source: 'voice', text: 'Please, send passenger via Up main.' });
  expect(spoken.result.language.outcome).toEqual({ type: 'control', result: 'granted' });
  await expect(page.locator('#language-intent')).toHaveText('Interpreted: send Passenger via Up main.');
  await expect(page.locator('#language-outcome')).toContainText('Route granted.');
  expect(routeLocks(spoken.result.snapshot, 'passenger')).toHaveProperty('block:up-ne-liftout');
});

for (const kind of ['class-37', 'distributed-freight']) {
  test(`the ${kind} desk exposes and submits only its train controls`, async ({ page, startCab }) => {
    const server = await startCab({ args: ['--locomotive-cab', kind], tickMs: 350 });
    const freight = kind === 'distributed-freight';
    await page.setViewportSize({ width: 390, height: 844 });
    await visit(page, server.origin + '/cab');
    await expect(page.locator('#desk-title')).toHaveText(freight ? /Distributed freight/ : /Class 37/);
    await expect(page.locator('#live-throttle')).toBeHidden();
    await expect(page.locator('#desk-power')).toBeDisabled();
    if (freight) {
      await expect(page.locator('#desk-remote-power')).toBeVisible();
      await expect(page.locator('#desk-dynamic-brake')).toBeVisible();
      await expect(page.locator('#desk-aws-acknowledge')).toBeHidden();
    } else {
      await expect(page.locator('#desk-remote-power')).toBeHidden();
      await expect(page.locator('#desk-dynamic-brake')).toBeHidden();
      await expect(page.locator('#desk-aws-acknowledge')).toBeVisible();
    }
    expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true);

    await command(page, 'start', '#live-start', 'applied');
    const { result: acquired } = await command(page, 'acquire', '#live-acquire', 'acquired');
    expect(acquired.snapshot.state.leases.passenger.owner).toBe('manual');
    await expect(page.locator('#desk-reverser')).toBeDisabled();
    await expect(page.locator('#desk-apply')).toBeDisabled();
    const { result: horn } = await command(page, 'cab_horn', '#desk-horn', 'applied');
    expect(horn.snapshot.locomotive_cab.horn_count).toBe(1);

    await setRange(page, '#desk-power', 63);
    if (freight) await setRange(page, '#desk-remote-power', 70);
    const { result: drive } = await command(page, 'cab_drive', '#desk-apply', 'applied');
    expect(drive.snapshot.locomotive_cab.drive).toMatchObject({ power: 63, remote_power: freight ? 70 : 0 });
    expect(routeLocks(drive.snapshot, 'passenger')).toEqual(routeLocks(acquired.snapshot, 'passenger'));
    await expect(page.locator('#desk-apply')).toBeDisabled();
  });
}

test('whole-session recovery blocks cab commands until fresh proof then explicit acknowledgement', async ({ page, context, startCab }, testInfo) => {
  const server = await startCab({
    args: ['--session-recovery', '--live-language'],
    checkpoint: testInfo.outputPath('session.json'),
    tickMs: 350,
  });
  const tv = await context.newPage();
  await Promise.all([visit(page, server.origin + '/cab'), visit(tv, server.origin + '/tv')]);
  await command(page, 'start', '#live-start', 'applied');
  const { result: acquired } = await command(page, 'acquire', '#live-acquire', 'acquired');
  const heldLocks = routeLocks(acquired.snapshot, 'shunter');
  expect(Object.keys(heldLocks).length).toBeGreaterThan(0);
  await page.locator('#language-text').fill('Send passenger via Up main');
  await page.locator('#session-fault').selectOption('point');
  const { result: fault } = await command(page, 'inject_session_fault', '#live-inject-session-fault', 'applied');
  expect(fault.snapshot.session_recovery.hold.reason).toBe('point');
  expect(routeLocks(fault.snapshot, 'shunter')).toEqual(heldLocks);
  await expect(page.locator('#live-feedback')).toHaveText('Point feedback lost. Movement held for recovery.');
  await expect(tv.locator('#session-recovery-alert')).toContainText('Recovery required');
  await expect(tv.locator('#session-recovery-detail')).toContainText('Route locks retained.');
  await expect(tv.locator('#detector-status')).toBeHidden();
  await expect(page.locator('#live-acknowledge-session-recovery')).toBeDisabled();
  await expect(page.locator('#live-apply-speed')).toBeDisabled();
  await expect(page.locator('#language-submit')).toBeDisabled();

  const { result: sampled } = await command(page, 'sample_session_recovery', '#live-sample-session-recovery', 'applied');
  expect(sampled.snapshot.session_recovery.hold).toMatchObject({
    standstill_verified: true,
    station_ready: true,
    detectors_ready: true,
    points_ready: true,
  });
  await expect(page.locator('#live-feedback')).toHaveText('Fresh recovery feedback confirmed.');
  await expect(tv.locator('#session-recovery-detail')).toContainText('Awaiting cab acknowledgement.');
  expect(routeLocks(sampled.snapshot, 'shunter')).toEqual(heldLocks);
  await expect(page.locator('#live-apply-speed')).toBeDisabled();
  await expect(page.locator('#language-submit')).toBeDisabled();

  const { result: acknowledged } = await command(page, 'acknowledge_session_recovery', '#live-acknowledge-session-recovery', 'applied');
  expect(acknowledged.snapshot.session_recovery.hold).toBeNull();
  await expect(page.locator('#live-feedback')).toHaveText('Session recovery acknowledged.');
  await expect(tv.locator('#session-recovery-alert')).toBeHidden();
  await expect(page.locator('#language-submit')).toBeEnabled();
});
