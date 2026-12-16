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
