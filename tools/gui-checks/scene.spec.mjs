import { fileURLToPath } from 'node:url';
import { expect, test, visit } from './coverage-fixture.mjs';
import { launchMaryport } from './support.mjs';

const args = ['--maryport-r13', '--signalled-timetable'];

async function geometry(tv) {
  return tv.evaluate(() => ['#layout-environment', '#layout-map', '#authority-title'].map(id => {
    const { x, y, width, height } = document.querySelector(id).getBoundingClientRect();
    return [x, y, width, height];
  }));
}

test('R13 cab sliders change both displays and hold the clock while the shunter moves', async ({ page: cab, context }) => {
  const live = await launchMaryport({ args, tickMs: 300 });
  try {
    const tv = await context.newPage();
    await tv.setViewportSize({ width: 1920, height: 1080 });
    await cab.setViewportSize({ width: 1600, height: 900 });
    await Promise.all([visit(cab, live.origin + '/cab'), visit(tv, live.origin + '/tv')]);
    await expect(tv.locator('#layout-clock')).toHaveText('16:30');
    await expect(tv.locator('#scene-sliders-toggle')).toBeHidden();
    await expect(tv.locator('#scene-sliders')).toBeHidden();
    const before = await geometry(tv);
    const panel = cab.locator('#scene-sliders');
    const toggle = cab.locator('#scene-sliders-toggle');
    await expect(panel).toBeHidden();
    await toggle.click();
    await expect(panel.getByRole('slider')).toHaveCount(3);
    await cab.locator('#layout-weather-slider').press('ArrowRight');
    await expect(tv.locator('#layout-conditions')).toHaveText('Day · Rain');
    await cab.locator('#layout-season-slider').press('End');
    await expect(tv.locator('#season-name')).toHaveText('Winter');
    const hold = cab.locator('#layout-clock-hold');
    await expect(hold).toHaveText('Hold time');
    await hold.click();
    await expect(hold).toHaveAttribute('aria-pressed', 'true');
    await expect(hold).toHaveText('Resume time');

    // One minute before winter sunset, then cross the boundary with the keyboard.
    const time = cab.locator('#layout-time-slider');
    await expect(time).toHaveAttribute('min', '0');
    await expect(time).toHaveAttribute('max', '1439');
    await expect(time).toHaveAttribute('step', '1');
    await time.fill('948');
    await expect(tv.locator('#layout-clock')).toHaveText('15:48');
    await expect(tv.locator('#layout-conditions')).toHaveText('Day · Rain');
    await time.press('ArrowRight');
    for (const display of [cab, tv]) {
      await expect(display.locator('#layout-clock-label')).toHaveText('Time held');
      await expect(display.locator('#layout-clock')).toHaveText('15:49');
      await expect(display.locator('#season-date')).toHaveText('21 Dec · GMT');
      await expect(display.locator('#sunset')).toHaveText('15:49');
      await expect(display.locator('#layout-conditions')).toHaveText('Dusk · Rain');
    }
    await expect(cab.locator('#layout-weather-slider-value')).toHaveText('Rain');
    await expect(cab.locator('#layout-season-slider-value')).toHaveText('Winter');
    await expect(cab.locator('#layout-time-slider-value')).toHaveText('15:49');
    // Keep the keyboard focus ring clear of the time scale and Hold button.
    await expect(time).toBeFocused();
    const tracks = await panel.getByRole('slider').evaluateAll(inputs =>
      inputs.map(input => input.getBoundingClientRect().top));
    expect(new Set(tracks).size).toBe(1);
    const focus = await time.evaluate(input => {
      const style = getComputedStyle(input);
      const width = parseFloat(style.outlineWidth);
      const edge = width + parseFloat(style.outlineOffset);
      const track = input.getBoundingClientRect();
      return {
        visible: width > 0 && style.outlineStyle !== 'none',
        clearOfButton: track.top - edge >= document.querySelector('#layout-clock-hold').getBoundingClientRect().bottom,
        clearOfScale: track.bottom + edge <= input.nextElementSibling.getBoundingClientRect().top,
      };
    });
    expect(focus).toEqual({ visible: true, clearOfButton: true, clearOfScale: true });
    await expect(cab.locator('#operator-qr')).toBeHidden();
    await expect(cab.locator('#operator-pair-link')).toBeHidden();
    await cab.screenshot({ path: fileURLToPath(new URL('../../target/displays/scene-sliders.png', import.meta.url)) });

    await toggle.click();
    await expect(panel).toBeHidden();
    await expect(cab.locator('#layout-weather')).toHaveValue('rain');
    await expect(cab.locator('#layout-season')).toHaveValue('winter');
    await cab.locator('#live-start').click();
    await expect.poll(async () => (await live.state()).state.railway.locomotives
      .find(train => train.id === 'shunter').speed_mm_per_tick).toBeGreaterThan(0);
    await expect(tv.locator('#tick')).not.toHaveText('0');
    await expect(tv.locator('#layout-clock')).toHaveText('15:49');
    expect(await geometry(tv)).toEqual(before);
    await toggle.click();
    await expect(time).toHaveValue('949');
    await hold.click();
    await expect(hold).toHaveAttribute('aria-pressed', 'false');
    for (const display of [cab, tv]) {
      await expect(display.locator('#layout-clock-label')).toHaveText('Layout time');
      await expect(display.locator('#layout-clock')).not.toHaveText('15:49');
      await expect(display.locator('#layout-clock')).toHaveText(/^\d\d:[0-5]9$/);
    }
    expect(await geometry(tv)).toEqual(before);
  } finally {
    await live.close();
  }
});

test('phone time slider preserves a drag through polling and rejects the missing spring hour', async ({ page: cab }) => {
  const live = await launchMaryport({ args });
  try {
    await cab.setViewportSize({ width: 390, height: 844 });
    await visit(cab, live.origin + '/cab');
    const date = cab.locator('#layout-date');
    await date.fill('2026-03-29');
    await date.blur();
    await expect(cab.locator('#season-date')).toHaveText('29 Mar · BST');
    await cab.locator('#scene-sliders-toggle').click();
    const panel = cab.locator('#scene-sliders');
    await expect(panel).toBeVisible();
    expect(await panel.evaluate(node => {
      const { left, right } = node.getBoundingClientRect();
      return left >= 0 && right <= innerWidth && node.scrollWidth <= node.clientWidth;
    })).toBe(true);
    const time = cab.locator('#layout-time-slider');
    const preview = cab.locator('#layout-time-slider-value');
    await expect(time).toHaveValue('990');
    const edits = [];
    cab.on('request', request => {
      if (request.url().endsWith('/api/cab') && request.postDataJSON().action === 'set_layout_time') {
        edits.push(request.postDataJSON().minute_of_day);
      }
    });

    // Send real pointer events. Keep the thumb down over two live polls.
    await time.scrollIntoViewIfNeeded();
    const { x, y, width, height } = await time.boundingBox();
    await cab.mouse.move(x + width * 0.65, y + height / 2);
    await cab.mouse.down();
    await cab.mouse.move(x + width * 0.4, y + height / 2, { steps: 5 });
    const minute = Number(await time.inputValue());
    expect(minute).toBeLessThan(720);
    const expected = [Math.floor(minute / 60), minute % 60].map(n => String(n).padStart(2, '0')).join(':');
    await expect(preview).toHaveText(expected);
    for (let i = 0; i < 2; i++) await cab.waitForResponse('**/api/state');
    await expect(time).toHaveValue(String(minute));
    await expect(preview).toHaveText(expected);
    await expect(cab.locator('#layout-clock')).toHaveText('16:30');
    expect(edits).toEqual([]);
    await cab.mouse.up();
    await expect(cab.locator('#layout-clock')).toHaveText(expected);
    expect(edits).toEqual([minute]);

    const [refused] = await Promise.all([cab.waitForResponse('**/api/cab'), time.fill('90')]);
    expect(refused.status()).toBe(409);
    await expect(cab.locator('#scene-error')).toBeVisible();
    await expect(cab.locator('#scene-error')).toContainText('missing spring hour');
    await expect(time).toHaveValue(String(minute));
    await expect(preview).toHaveText(expected);
    expect((await live.state()).layout_effects.minute_of_day).toBe(minute);
  } finally {
    await live.close();
  }
});

test('a manual cab heartbeat preserves a weather drag under five route locks', async ({ page: cab }) => {
  const live = await launchMaryport({ args, tickMs: 700 });
  const reply = action => cab.waitForResponse(response => response.url().endsWith('/api/cab')
    && response.request().postDataJSON().action === action, { timeout: 8000 });
  try {
    await visit(cab, live.origin + '/cab');
    await cab.locator('#scene-sliders-toggle').click();
    await cab.locator('#live-start').click();
    const [takeover] = await Promise.all([reply('acquire'), cab.locator('#live-acquire').click()]);
    const acquired = await takeover.json();
    expect(acquired.outcome).toBe('acquired');
    const locks = acquired.snapshot.state.railway.locks;
    expect(Object.keys(locks)).toHaveLength(5);

    const weather = cab.locator('#layout-weather-slider');
    await expect(weather).toBeEnabled();
    await weather.scrollIntoViewIfNeeded();
    const { x, y, width, height } = await weather.boundingBox();
    await cab.mouse.move(x + 9, y + height / 2);
    await cab.mouse.down();
    await cab.mouse.move(x + width / 2, y + height / 2, { steps: 4 });
    await expect(weather).toHaveValue('1');
    const heartbeat = await (await reply('heartbeat')).json();
    expect(heartbeat.outcome).toBe('applied');
    await cab.waitForResponse('**/api/state');
    await expect(weather).toHaveValue('1');
    expect((await live.state()).layout_effects.weather).toBe('clear');
    const [change] = await Promise.all([reply('set_weather'), cab.mouse.up()]);
    const { snapshot } = await change.json();
    expect(snapshot.layout_effects.weather).toBe('rain');
    expect(snapshot.state.leases.shunter.owner).toBe('manual');
    expect(snapshot.state.railway.locks).toEqual(locks);
  } finally {
    await live.close();
  }
});
