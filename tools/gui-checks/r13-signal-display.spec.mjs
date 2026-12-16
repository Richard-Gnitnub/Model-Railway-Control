import { fileURLToPath } from 'node:url';
import { expect, test, visit } from './coverage-fixture.mjs';
import { launchMaryport } from './support.mjs';

const settings = { args: ['--maryport-r13', '--signalled-timetable'], tickMs: 250 };
const capture = name => fileURLToPath(new URL(`../../target/displays/r13-${name}.png`, import.meta.url));
const shunter = snapshot => snapshot.state.railway.locomotives.find(train => train.id === 'shunter');
const northStops = [
  { id: 'up-north-stop', approach_block: 'up-north', protected_block: 'up-ne-liftout', aspect: 'red' },
  { id: 'down-north-stop', approach_block: 'down-north', protected_block: 'down-ne-liftout', aspect: 'red' },
];

// Follow the housing through layout changes. Read the finished pixels, so a
// mirrored, missing or obscured lamp fails even when the text panel is right.
function locateGroundHead() {
  const arc = CanvasRenderingContext2D.prototype.arc;
  CanvasRenderingContext2D.prototype.arc = function (x, y, radius, ...rest) {
    if (this.canvas.id === 'diagram' && radius >= 3
        && Math.abs(x) === radius + 1 && Math.abs(y) === radius + 1) {
      const { a, d, e, f } = this.getTransform();
      window.groundHead = { cx: e, cy: f, dx: Math.abs(a * x), dy: Math.abs(d * y) };
    }
    return arc.call(this, x, y, radius, ...rest);
  };
}

async function groundLamps(page) {
  return page.locator('#diagram').evaluate(canvas => {
    if (!window.groundHead) return null;
    const { cx, cy, dx, dy } = window.groundHead;
    const ctx = canvas.getContext('2d');
    const rgb = (x, y) => Array.from(ctx.getImageData(x, y, 1, 1).data).slice(0, 3);
    return { upperLeft: rgb(cx - dx, cy - dy), red: rgb(cx - dx, cy + dy), common: rgb(cx + dx, cy + dy) };
  });
}

async function expectNorthStops(page) {
  const panel = page.locator('#north-stops');
  await expect(panel).toBeVisible();
  await expect(panel.locator('[data-north-stop]')).toHaveCount(2);
  for (const { id } of northStops) {
    const stop = panel.locator(`[data-north-stop="${id}"]`);
    await expect(stop).toHaveAttribute('data-aspect', 'red');
    await expect(stop).toContainText('Stop');
  }
}

test('R13 distinguishes a paused set-out past XO3 from the protected stop', async ({ page: cab }) => {
  const live = await launchMaryport(settings);
  try {
    await visit(cab, live.origin + '/cab');
    const order = cab.locator('#manual-goods');
    const guidance = cab.locator('#manual-guidance');
    const apply = cab.locator('#live-apply-speed');
    const release = cab.locator('#live-release');
    async function drive() {
      await cab.locator('#live-speed').fill('95');
      await apply.click();
    }
    for (const operation of ['start', 'face_siding', 'set_out']) {
      await expect(order).toHaveAttribute('data-operation', operation);
      await order.click();
    }
    await cab.locator('#live-acquire').click();
    await drive();
    await expect.poll(async () => shunter(await live.state()).block,
      { timeout: 12_000, intervals: [75] }).toBe('goods-siding');
    await cab.locator('#live-stop').click();
    await expect.poll(async () => shunter(await live.state()).speed_mm_per_tick).toBe(0);
    const paused = await live.state();
    const train = shunter(paused);
    expect(train.active_route).toBe('up-to-siding');
    expect(train.position_mm).toBeGreaterThan(0);
    expect(paused.state.leases.shunter).toMatchObject({ owner: 'manual', requested_speed_mm_per_tick: 0 });
    expect(paused.state.railway.locks['point:xo3-yard'].locomotive).toBe('shunter');
    const entry = paused.state.route_signals.find(signal => signal.id === 'workington-shunt');
    expect(entry).toMatchObject({ aspect: 'red', holds_movement: false });
    await expect(guidance).toBeVisible();
    await expect(guidance).toContainText('XO3 behind');
    await expect(guidance).toContainText('mm to stop');
    await expect(guidance).toContainText('Set throttle');
    // On this leg the wagon leads towards end A, whose coordinate is zero.
    expect((await guidance.innerText()).replaceAll(',', '')).toContain(`${train.position_mm} mm to stop`);
    await expect(apply).toBeEnabled();
    await expect(order).toBeHidden();
    await cab.screenshot({ path: capture('paused-set-out-cab'), fullPage: true });

    // Alter only the observations seen by this cab. Never change authority.
    for (const [alter, warning] of [
      [signal => { signal.holds_movement = true; }, 'Signal holding'],
      [signal => { signal.points.pop(); }, 'Check the route'],
      [signal => { signal.points[1].observed = 'normal'; }, 'Check the route'],
    ]) {
      await cab.route('**/api/state', async route => {
        const response = await route.fetch();
        const view = await response.json();
        alter(view.state.route_signals.find(s => s.id === 'workington-shunt'));
        await route.fulfill({ response, json: view });
      });
      await expect(guidance).toContainText(warning);
      await cab.unroute('**/api/state');
      await expect(guidance).toContainText('Set throttle');
    }
    await drive();
    await expect.poll(async () => shunter(await live.state()).active_route, { timeout: 8_000 }).toBeNull();
    const arrived = await live.state();
    expect(shunter(arrived)).toMatchObject({ block: 'goods-siding', position_mm: 0, speed_mm_per_tick: 0 });
    expect(arrived.operating_session.movements.find(m => m.id === 'goods-set-out').status).toBe('completed');
    await expect(guidance).not.toContainText('mm to stop');
    await release.click();
    await expect(order).toHaveAttribute('data-operation', 'uncouple');
  } finally {
    await live.close();
  }
});

test('R13 shows the goods ground signal and independent north stops during east approaches',
  async ({ page: tv, context }) => {
    const live = await launchMaryport(settings);
    try {
      const cab = await context.newPage();
      await tv.addInitScript(locateGroundHead);
      await tv.setViewportSize({ width: 1920, height: 1080 });
      await Promise.all([visit(tv, live.origin + '/tv'), visit(cab, live.origin + '/cab')]);
      const exit = tv.locator('[data-signal="goods-exit"]');
      const entry = tv.locator('[data-signal="goods-entry"]');
      await expect(exit).toHaveAttribute('data-kind', 'ground');
      await expect(exit).toContainText('Ground · Stop');
      const dark = [43, 65, 75], white = [255, 245, 220];
      await expect.poll(() => groundLamps(tv)).toEqual({ upperLeft: dark, red: [255, 98, 111], common: white });
      await expectNorthStops(tv);
      await expectNorthStops(cab);
      const ready = await live.state();
      const proofs = {
        'workington-shunt': ['xo3-main', 'xo3-yard'],
        'goods-entry': ['xo3-yard'],
        'goods-exit': ['xo3-yard'],
        'platform-up': ['t1', 't2', 'xo1-down', 'xo1-up', 'xo2-down', 'xo2-up', 'xo3-main'],
        'down-circuit': ['t1', 't2', 'xo1-down', 'xo2-down'],
      };
      proofs['up-lift-out'] = proofs['platform-up'];
      proofs['down-lift-out'] = proofs['down-circuit'];
      expect(ready.state.route_signals).toHaveLength(7);
      for (const [id, points] of Object.entries(proofs)) {
        const signal = ready.state.route_signals.find(s => s.id === id);
        expect(signal.points.map(point => point.id).sort()).toEqual(points);
      }
      expect(ready.north_stops).toHaveLength(2);
      for (const stop of northStops) expect(ready.north_stops).toContainEqual(expect.objectContaining(stop));

      await cab.locator('#live-start').click();
      await expect(exit).toContainText('Ground · Shunt', { timeout: 16_000 });
      await expect.poll(() => groundLamps(tv)).toEqual({ upperLeft: white, red: dark, common: white });
      await expect(entry).toHaveAttribute('data-aspect', 'red');
      await expect(tv.locator('[data-signal="up-lift-out"]')).toHaveAttribute('data-aspect', 'green');
      await expectNorthStops(tv);
      await tv.screenshot({ path: capture('ground-shunt-1080p') });
      await expect(tv.locator('[data-signal="down-lift-out"]')).toHaveAttribute('data-aspect', 'green',
        { timeout: 15_000 });
      await expectNorthStops(tv);
      await expect(exit).toContainText('Ground · Stop');
      await expect(cab.locator('#manual-guidance')).toBeHidden();
    } finally {
      await live.close();
    }
  });

test('R13 missing or damaged north stops show unavailable and R12 keeps its original signals',
  async ({ page }) => {
    const live = await launchMaryport(settings);
    try {
      const ready = await live.state();
      let frame = ready;
      await page.route('**/api/state', route => route.fulfill({ json: frame }));
      await visit(page, live.origin + '/tv');
      await expectNorthStops(page);
      const panel = page.locator('#north-stops');
      const crossed = northStops.map((stop, i) => ({ ...stop, protected_block: northStops[1 - i].protected_block }));
      const forged = northStops.map(stop => ({ ...stop, aspect: 'green' }));
      for (const damaged of [undefined, forged, crossed]) {
        // Replace previously valid data. Neither stale stop lights nor invented
        // permission may survive a missing, false or misdirected observation.
        frame = { ...ready, revision: frame.revision + 1, north_stops: damaged };
        await expect(panel).toContainText('Unavailable');
        await expect(panel.locator('[data-aspect="green"], [data-aspect="red"]')).toHaveCount(0);
        await expect(panel).not.toContainText('Proceed');
        frame = { ...ready, revision: frame.revision + 1 };
        await expectNorthStops(page);
      }
      await page.unroute('**/api/state');
    } finally {
      await live.close();
    }

    const r12 = await launchMaryport({ args: ['--signalled-timetable'] });
    try {
      await visit(page, r12.origin + '/tv');
      await expect(page.locator('#route-signals [data-signal]')).toHaveCount(7);
      await expect(page.locator('#north-stops')).toBeHidden();
      await expect(page.locator('[data-signal="goods-exit"]')).toContainText('Red · Stop');
      await expect(page.locator('[data-signal="goods-exit"]')).not.toHaveAttribute('data-kind', 'ground');
    } finally {
      await r12.close();
    }
  });
