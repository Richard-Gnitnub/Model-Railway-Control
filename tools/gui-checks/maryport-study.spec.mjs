import { fileURLToPath } from 'node:url';
import { expect, test } from '@playwright/test';

test('Study C traces all four ground semaphore routes by disc and keyboard', async ({ page }) => {
  await page.setViewportSize({ width: 1600, height: 1130 });
  await page.goto(new URL('../../docs/maryport-cab-view-c.svg', import.meta.url).href);
  const routes = page.locator('#disc-routes .shunt');
  await expect(routes).toHaveCount(4);

  // Hit the actual disc centres, independently of where the SVG puts its hover targets.
  const discs = [[32, 249, 611], [35, 249, 639], [36, 508, 696], [33, 508, 724]];
  async function checkTrace(number) {
    for (const [lever] of discs) {
      const route = page.locator(`#route-${lever}`);
      await expect(route.locator('.trace')).toHaveCSS('opacity', lever === number ? '1' : '0');
    }
  }
  await checkTrace(null);
  for (const [number, x, y] of discs) {
    await page.mouse.move(x, y);
    await checkTrace(number);
    const lever = page.locator(`#route-${number} .lever`);
    const box = await lever.boundingBox();
    expect(Math.abs(box.y + box.height / 2 - y)).toBeLessThan(6);
    expect(Math.abs(box.x + box.width / 2 - x)).toBeLessThan(40);
    await page.screenshot({
      path: fileURLToPath(new URL(`../../target/displays/study-c-${number}.png`, import.meta.url)),
    });
  }
  await page.mouse.move(10, 10);
  await checkTrace(null);
  await routes.first().focus();
  for (const [number] of discs) {
    await expect(page.locator(`#route-${number}`)).toBeFocused();
    await checkTrace(number);
    await page.keyboard.press('Tab');
  }
  await checkTrace(null);
});

test('R13 pelmet study highlights all four views and keeps the blind return visible', async ({ page }) => {
  await page.setViewportSize({ width: 2020, height: 1800 });
  await page.goto(new URL('../../docs/maryport-r13-camera.svg', import.meta.url).href);
  const lenses = ['A', 'B', 'C', 'D'];
  const blind = page.locator('#blind-return');
  await expect(blind).toBeVisible();
  await expect(blind).toHaveAttribute('fill', 'url(#blind)');
  await expect(page.locator('#map .spot')).toHaveCount(13);
  await expect(page.locator('#map .sample')).toHaveCount(6);
  await expect(page.locator('#B1 + text')).toHaveText('B1 Up stop');
  await expect(page.locator('#B2 + text')).toHaveText('B2 Start');
  const profile = page.locator('#t2-profile');
  await expect(profile).toBeInViewport({ ratio: 1 });
  await expect(profile).toContainText('Sectional release remains observation only');
  for (const key of ['ms47', 'e', 'm', 'stop']) {
    await expect(page.locator('#t2-' + key)).toBeVisible();
  }
  // The timing label shares the throat with the existing wagon observation.
  const wagon = await page.locator('#B3 + text').boundingBox();
  const timing = await page.locator('#t2-m + text').boundingBox();
  expect(wagon.y + wagon.height).toBeLessThan(timing.y);
  await page.mouse.move(10, 10);
  await page.screenshot({
    path: fileURLToPath(new URL('../../target/displays/r13-pelmet-study.png', import.meta.url)),
  });
  // Check the visible signal layer and the triangles independently of the camera targets.
  const signals = page.locator('#signals > g');
  await expect(signals).toHaveCount(10);
  await expect(page.locator('#signals .head')).toHaveCount(8);
  await expect(page.locator('#signals .disc')).toHaveCount(4);
  await expect(page.locator('#signals .feather')).toHaveCount(2);
  for (const signal of await signals.all()) {
    await expect(signal.locator('.name')).toBeInViewport({ ratio: 1 });
    await expect(signal.locator('.facing')).toBeVisible();
    await signal.focus();
    await expect(signal.locator('.facing')).toHaveCSS('fill', 'rgb(255, 225, 113)');
  }
  // C1 is shared with MS45. Keep the Down Through caption clear of boundary E.
  const through = await page.locator('#down-circuit .detail').last().boundingBox();
  const boundary = await page.locator('#t2-e + text').boundingBox();
  expect(through.y + through.height).toBeLessThan(boundary.y);
  await page.locator('#ms47 .name').hover();
  await expect(page.locator('#ms47 .facing')).toHaveCSS('fill', 'rgb(255, 225, 113)');
  await page.mouse.move(10, 10);
  await expect(page.locator('#ms47 .facing')).toHaveCSS('fill', 'rgb(255, 255, 255)');
  // Operate the drawing through both pointer and keyboard at cab-plan scale.
  for (const key of lenses) {
    await page.locator('#camera-' + key).hover();
    await expect(page.locator('#field-' + key)).toHaveCSS('fill-opacity', '0.25');
    await page.mouse.move(10, 10);
    await expect(page.locator('#field-' + key)).toHaveCSS('fill-opacity', '0.095');
  }
  await page.locator('#view-A').focus();
  for (const key of lenses) {
    await expect(page.locator('#view-' + key)).toBeFocused();
    await expect(page.locator('#field-' + key)).toHaveCSS('fill-opacity', '0.25');
    await page.keyboard.press('Tab');
  }
  await expect(blind).toBeVisible();
});

test('R13 automatic signalling plan pairs both platform homes and starters', async ({ page }) => {
  await page.setViewportSize({ width: 1670, height: 1440 });
  await page.goto(new URL('../../docs/maryport-r13-automatic.svg', import.meta.url).href);
  for (const [id, working] of [
    ['up-route', 'MS14 to the platform · MS31 to Workington'],
    ['down-route', 'MS48 to the platform · MS47 to Carlisle'],
  ]) {
    const entry = page.locator('#' + id + ' text').last();
    await expect(entry).toBeInViewport({ ratio: 1 });
    await expect(entry).toHaveText(working);
  }
  await page.screenshot({
    path: fileURLToPath(new URL('../../target/displays/r13-automatic-plan.png', import.meta.url)),
  });
});
