import { fileURLToPath, pathToFileURL } from 'node:url';
import { expect, test } from '@playwright/test';
import { displayPath, launchMaryport } from './support.mjs';

test.use({ viewport: { width: 1600, height: 900 } });

// Keep only the simulator viewport. Never capture a pairing dialogue or URL.
async function capture(page, name) {
  await expect(page.locator('#operator-qr')).toBeHidden();
  await expect(page.locator('#operator-pair-link')).toBeHidden();
  const path = fileURLToPath(new URL(`../../target/displays/${name}.png`, import.meta.url));
  await page.screenshot({ path });
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true);
}

test('offline Maryport and eight-train overviews fit the display', async ({ page }) => {
  await page.emulateMedia({ reducedMotion: 'reduce' });
  await page.goto(pathToFileURL(displayPath).href);
  await expect(page.locator('#scenario-title')).toHaveText('Maryport R12');
  await expect(page.locator('#diagram')).toBeInViewport();
  await page.getByRole('button', { name: 'Next frame' }).click();
  await capture(page, 'b11');
  await page.getByRole('combobox', { name: 'Scenario' }).selectOption({ label: 'Eight-train timetable' });
  await expect(page.locator('#trains > li')).toHaveCount(8);
  await expect(page.locator('#diagram')).toBeInViewport();
  await capture(page, 'b09');
});

test('live views never substitute a replay while waiting for a connection', async ({ page }) => {
  const live = await launchMaryport();
  try {
    for (const view of ['tv', 'cab']) {
      await page.route('**/api/state', route => route.abort());
      await page.goto(live.origin + '/' + view);
      await expect(page.locator('#mode-status')).toHaveText('Connection lost');
      expect.soft(await page.locator('#diagram').isVisible(), view).toBe(false);
      expect.soft(await page.locator('#trains li').count(), view).toBe(0);
      await page.unroute('**/api/state');
      await expect(page.locator('#mode-status')).toHaveText('Live simulation');
      await expect(page.locator('#diagram')).toBeVisible();
      await expect(page.locator('#trains li')).toHaveCount(2);
    }
  } finally {
    await live.close();
  }
});

async function backdrop(page) {
  return page.locator('#layout-map').evaluate(map => {
    const { x, y, width, height } = map.getBoundingClientRect();
    const layers = [map, map.querySelector('#diagram')].flatMap(element =>
      [null, '::before', '::after'].map(pseudo => {
        const style = getComputedStyle(element, pseudo);
        return [style.backgroundColor, style.backgroundImage, style.animationName];
      }));
    return { x, y, width, height, layers };
  });
}

test('lighting and weather update on TV without moving or recolouring the map', async ({ page: tv, context }) => {
  const live = await launchMaryport({ args: ['--layout-effects'], tickMs: 300 });
  try {
    const cab = await context.newPage();
    await Promise.all([tv.goto(live.origin + '/tv'), cab.goto(live.origin + '/cab')]);
    const conditions = tv.locator('#layout-conditions');
    const clock = tv.locator('#layout-clock');
    await expect(clock).toBeVisible();
    await expect(clock).toHaveText('16:30');
    await expect(conditions).toBeVisible();
    await expect(conditions).toHaveText('Day · Clear');
    const start = await backdrop(tv);
    await cab.locator('#live-start').click();
    await expect(clock).not.toHaveText('16:30');
    await capture(tv, 'tv-clear');
    await capture(cab, 'cab');
    await cab.locator('#layout-weather').selectOption('rain');
    await expect(conditions).toHaveText(/^(Dusk|Night) · Rain$/, { timeout: 12000 });
    const rain = await backdrop(tv);
    await capture(tv, 'tv-rain');
    await cab.locator('#layout-weather').selectOption('fog');
    await expect(conditions).toHaveText(/ · Fog$/);
    const fog = await backdrop(tv);
    await capture(tv, 'tv-fog');
    for (const frame of [start, rain, fog]) {
      expect.soft(frame.layers.every(([, , animation]) => animation === 'none')).toBe(true);
      expect.soft(frame).toEqual(start);
    }
  } finally {
    await live.close();
  }
});

test('the Class 37 desk fits a phone viewport under cab control', async ({ page }) => {
  const live = await launchMaryport({ args: ['--locomotive-cab', 'class-37'] });
  try {
    await page.setViewportSize({ width: 390, height: 844 });
    await page.goto(live.origin + '/cab');
    await page.locator('#live-start').click();
    await page.locator('#live-acquire').click();
    await expect(page.locator('#desk-power')).toBeEnabled();
    await page.evaluate(() => window.scrollTo(0, 0));
    await capture(page, 'phone');
  } finally {
    await live.close();
  }
});
