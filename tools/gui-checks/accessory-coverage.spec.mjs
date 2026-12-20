import { expect, test, visit } from './coverage-fixture.mjs';
import { launchMaryport } from './support.mjs';

const options = { args: ['--accessory-node-drill'], tickMs: 100 };

test('Fullscreen keeps accessory proof visible and the TV read only', async ({ page: tv, request }) => {
  const live = await launchMaryport(options);
  try {
    // Keep the TV in the foreground for Chromium's native fullscreen gesture.
    // The separate cab sends real commands without switching browser tabs.
    const command = async action => {
      const { run_id, revision } = await live.state();
      const response = await request.post(live.origin + '/api/cab', {
        headers: { Origin: live.origin }, data: { run_id, revision, action },
      });
      expect(response.status()).toBe(200);
    };
    const writes = [];
    tv.on('request', r => { if (r.method() === 'POST') writes.push(r.url()); });
    await tv.setViewportSize({ width: 1920, height: 1080 });
    await visit(tv, live.origin + '/tv');
    await expect(tv.locator('#status')).toHaveText('Awaiting route');
    await tv.locator('a[href="/tv"]').focus();
    await tv.keyboard.press('Tab');
    const toggle = tv.locator('#fullscreen');
    await expect(toggle).toBeFocused();
    await expect(toggle).toHaveCSS('outline-style', 'solid');
    await toggle.click();
    await expect(toggle).toHaveText('Exit fullscreen');
    await command('reserve');
    await expect(tv.locator('#status')).toHaveText('Ready to move');
    await expect(tv.locator('#signal-clear')).toHaveText('Made');
    await expect(tv.locator('#signal-proof-note')).toBeInViewport();
    await expect(tv.locator('[data-action]:visible')).toHaveCount(0);
    await command('power_loss');
    await expect(tv.locator('#signal-proof-note')).toHaveText('Unverified');
    await expect(tv.locator('#signal-observed')).toHaveText('Unknown');
    expect(await tv.evaluate(() => document.fullscreenElement === document.documentElement)).toBe(true);
    await toggle.click();
    await expect(toggle).toHaveText('Fullscreen');
    expect(await tv.evaluate(() => document.fullscreenElement)).toBeNull();
    await expect(tv.locator('#status')).toHaveText('Recovery required');
    await expect(tv.locator('#lock-count')).toHaveText('3 locks');
    expect(writes).toEqual([]);
    expect((await live.state()).state).toMatchObject({ position: 0, power: false, can_move: false });
  } finally {
    await live.close();
  }
});

test('Stale accessory commands fail closed until fresh feedback without resubmission', async ({ page, request }) => {
  const live = await launchMaryport(options);
  try {
    // Another cab resets the drill while this client is receiving a cached view.
    const previous = await live.state();
    const sent = [];
    await page.route('**/api/state', route => sent.length
      ? route.fulfill({ status: 503 }) : route.fulfill({ json: previous }));
    page.on('request', r => {
      if (r.url().endsWith('/api/cab')) sent.push(r.postDataJSON());
    });
    await visit(page, live.origin + '/cab');
    const reserve = page.getByRole('button', { name: 'Request route' });
    await expect(reserve).toBeEnabled();
    const { run_id, revision } = previous;
    const reset = await request.post(live.origin + '/api/cab', {
      headers: { Origin: live.origin }, data: { run_id, revision, action: 'reset' },
    });
    expect(reset.status()).toBe(200);
    expect((await reset.json()).run_id).not.toBe(run_id);
    const [reply] = await Promise.all([page.waitForResponse('**/api/cab'), reserve.click()]);
    expect(reply.status()).toBe(409);
    await expect(page.locator('#connection')).toHaveText('Connection lost');
    await expect(reserve).toBeDisabled();
    await expect(page.locator('#recording')).toBeHidden();
    await expect(page.locator('#lock-count')).toHaveText('Unknown');
    await page.unroute('**/api/state');
    await expect(reserve).toBeEnabled();
    await expect(page.locator('#signal-observed')).toHaveText('Danger');
    await expect(page.locator('#recording')).toBeVisible();
    expect(sent).toEqual([{ run_id, revision, action: 'reserve' }]);
    expect((await live.state()).state).toMatchObject({ phase: 'idle', locks: {}, position: 0 });
    await reserve.click();
    await expect(page.locator('#status')).toHaveText('Ready to move');
    expect(sent).toHaveLength(2);
  } finally {
    await live.close();
  }
});
