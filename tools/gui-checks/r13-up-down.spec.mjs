import { fileURLToPath } from 'node:url';
import { expect, test, visit, closePage } from './coverage-fixture.mjs';
import { launchMaryport } from './support.mjs';

const settings = { args: ['--r13-up-down'], tickMs: 140 };
const capture = name => fileURLToPath(new URL(`../../target/displays/r13-up-down-${name}.png`, import.meta.url));
const head = (page, id) => page.locator(`#signal-targets [data-head="${id}"]`);
const names = {
  'workington-shunt': 'Workington shunt',
  'goods-entry': 'Goods siding entry',
  'goods-exit': 'Headshunt ground signal',
  'platform-up': 'Up platform starter',
  'up-lift-out': 'Up lift-out entry',
  'down-circuit': 'Down main starter',
  'down-lift-out': 'Down lift-out entry',
};

test('R13 names every signal and shows only opposing lift-out entries on cab and TV',
  async ({ page: tv, context }) => {
    const live = await launchMaryport(settings);
    try {
      const cab = await context.newPage();
      const errors = [];
      for (const page of [tv, cab]) page.on('pageerror', error => errors.push(error.message));
      await tv.setViewportSize({ width: 1920, height: 1080 });
      await Promise.all([visit(tv, live.origin + '/tv'), visit(cab, live.origin + '/cab')]);
      for (const page of [tv, cab]) {
        await expect(page.locator('#signal-targets button')).toHaveCount(7);
        await expect(page.locator('#north-stops')).toBeHidden();
        for (const [id, name] of Object.entries(names)) {
          await expect(head(page, id)).toHaveAccessibleName(name);
          await expect(page.locator(`[data-signal="${id}"] strong`)).toHaveAttribute('title', new RegExp(name));
        }
        const up = await head(page, 'up-lift-out').boundingBox();
        const down = await head(page, 'down-lift-out').boundingBox();
        // North points right on this plan. The East entry is on the lower curve.
        expect(down.y + down.height).toBeLessThan(up.y);
        expect(down.x).toBeGreaterThan(up.x);
      }
      const tip = tv.locator('#signal-tip');
      for (const [id, name] of Object.entries(names)) {
        await head(tv, id).hover();
        await expect(tip).toBeVisible();
        await expect(tip.locator('strong')).toHaveText(name);
      }
      await expect(tip).toContainText('Down lift-out from North');
      await tv.keyboard.press('Escape');
      await expect(tip).toBeHidden();
      await head(cab, 'goods-exit').focus();
      await expect(cab.locator('#signal-tip')).toContainText('Ground · Stop');
      await cab.screenshot({ path: capture('ground-cab'), fullPage: true });
      await cab.keyboard.press('Tab');
      await expect(cab.locator('#signal-tip strong')).toHaveText('Up platform starter');
      await expect(cab.locator('#manual-goods')).toHaveText('Start manual goods');
      expect((await live.state()).operating_session.tick).toBe(0);
      await head(tv, 'up-lift-out').hover();
      await expect(tip).toContainText('Up lift-out from East');
      await cab.locator('#live-start').click();
      await expect(tip).toContainText('Green · Proceed', { timeout: 12_000 });
      await tv.screenshot({ path: capture('up-tv') });
      await head(tv, 'down-lift-out').hover();
      await expect(tip).toContainText('Green · Proceed', { timeout: 12_000 });
      await expect(tip).toContainText('Down lift-out from North');
      await tv.screenshot({ path: capture('down-tv') });
      await expect(tip).toContainText('Red · Stop');
      await expect.poll(async () => (await live.state()).status, { timeout: 24_000 }).toBe('complete');
      await expect(tv.locator('#session-movements tr[data-state="completed"]')).toHaveCount(8);
      await expect(cab.locator('#mode-status')).toHaveText('Live simulation');
      expect(errors).toEqual([]);
    } finally {
      await live.close();
    }
  });

test('R13 drops stale tooltip aspects for a missing entry or a forged exit', async ({ browser }) => {
  const live = await launchMaryport(settings);
  const page = await browser.newPage({ hasTouch: true, deviceScaleFactor: 2, viewport: { width: 1100, height: 800 } });
  try {
    const ready = await live.state();
    const signals = ready.state.route_signals;
    const entry = signals.find(s => s.id === 'down-lift-out');
    let frame = ready;
    await page.route('**/api/state', route => route.fulfill({ json: frame }));
    await visit(page, live.origin + '/cab');
    await page.locator('#diagram-detail').click();
    await head(page, 'down-lift-out').tap();
    const tip = page.locator('#signal-tip');
    await expect(tip).toContainText('Down lift-out from North');
    await expect(tip).toContainText('Red · Stop');
    const exit = { ...entry, id: 'false-exit', approach_block: 'down-ne-liftout',
      protected_block: 'down-east', aspect: 'green' };
    for (const damaged of [signals.filter(s => s !== entry), [...signals, exit],
      signals.map(s => s === entry ? { ...s, approach_block: 'down-east', aspect: 'green' } : s)]) {
      frame = { ...ready, revision: frame.revision + 1, state: { ...ready.state, route_signals: damaged } };
      await expect(tip).toContainText('Unavailable');
      await expect(tip).not.toContainText('Proceed');
      await expect(head(page, 'false-exit')).toHaveCount(0);
      frame = { ...ready, revision: frame.revision + 1 };
      await expect(tip).toContainText('Red · Stop');
    }
    await page.locator('#diagram').tap({ position: { x: 12, y: 12 } });
    await expect(tip).toBeHidden();
  } finally {
    await closePage(page);
    await live.close();
  }
});
