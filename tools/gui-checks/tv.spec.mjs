import { pathToFileURL } from 'node:url';
import { expect, test } from '@playwright/test';
import { displayPath, launchMaryport } from './support.mjs';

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

test('standalone replay changes scenarios and plays without network requests', async ({ page }) => {
  const noErrors = expectNoBrowserErrors(page);
  const requests = [];
  await page.route(/^https?:/, route => {
    requests.push(route.request().url());
    return route.abort();
  });
  await page.emulateMedia({ reducedMotion: 'reduce' });
  await page.goto(pathToFileURL(displayPath).href);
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
    await page.goto(`${live.origin}/tv`);
    await expect(page.getByRole('button', { name: 'Pair phone' })).toBeVisible();
    await expect(page.locator('#replay-controls')).toBeHidden();
    await expect(page.locator('#cab-panel')).toBeHidden();

    for (const width of [526, 918, 282, 1280, 1920]) {
      await test.step(`${width} px with classic scrollbars`, async () => {
        await page.setViewportSize({ width, height: 720 });
        tick = 99;
        await expect(clock).toHaveText('99');
        await expect(conditions).toHaveText('Dawn · Fog');
        const before = await trackGeometry(page);
        expect(before.width).toBeGreaterThan(0);
        expect(before.height).toBeGreaterThan(0);
        expect(before.overflow).toBe(0);

        tick = 100;
        await expect(clock).toHaveText('100');
        await expect(conditions).toHaveText('Night · Clear');
        expect(await trackGeometry(page)).toEqual(before);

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

test('TV shows an emergency stop under locks and stays read-only', async ({ page, context }) => {
  const live = await launchMaryport({ args: ['--signalled-timetable'] });
  try {
    const noErrors = expectNoBrowserErrors(page);
    const commands = [];
    page.on('request', request => {
      if (request.method() !== 'GET') commands.push(request.method());
    });
    const cab = await context.newPage();
    await page.goto(`${live.origin}/tv`);
    await cab.goto(`${live.origin}/cab`);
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
