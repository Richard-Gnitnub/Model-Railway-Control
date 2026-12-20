import { expect, test, visit } from './coverage-fixture.mjs';
import { launchMaryport } from './support.mjs';

// Change only the observer's copy. No damaged observation or proposed
// movement is sent to the controller.
async function show(page, snapshot, damage, check) {
  const frame = structuredClone(snapshot);
  damage(frame);
  frame.revision++;
  await page.route('**/api/state', route => route.fulfill({ json: frame }));
  try {
    await check();
  } finally {
    await page.unroute('**/api/state');
  }
}

test('the cab rejects incomplete calls and impossible positions before a train can be started',
  async ({ page }) => {
    const live = await launchMaryport({ args: ['--r13-automatic'] });
    const start = page.locator('#live-start');
    const progress = page.locator('#service-progress');
    const errors = [];
    page.on('pageerror', error => errors.push(error.message));
    try {
      await visit(page, live.origin + '/cab');
      await expect(start).toBeEnabled();
      const snapshot = await live.state();
      const down = frame => frame.state.railway.locomotives.find(train => train.id === 'passenger-down');
      const arrivals = frame => frame.operating_session.movements;
      for (const damage of [
        frame => { delete frame.automatic_timetable; },
        frame => { delete frame.operating_session; },
        frame => { frame.state.railway.locomotives.splice(frame.state.railway.locomotives.indexOf(down(frame)), 1); },
        frame => { down(frame).active_route = 'down-from-platform'; down(frame).block = 'up-west'; },
        frame => { down(frame).position_mm = 0; }, // Rear outside its staging block.
        frame => { arrivals(frame).pop(); }, // Last train left with no onward working.
        frame => { arrivals(frame).find(m => m.id === 'down-1-in').route = 'down-through'; },
        frame => { arrivals(frame).find(m => m.id === 'up-2-out').locomotive = 'passenger-down'; },
        frame => { arrivals(frame).find(m => m.id === 'goods-return').id = 'goods-withdraw'; },
        frame => { arrivals(frame).find(m => m.id === 'goods-pickup').route = 'up-to-siding'; },
      ]) {
        await show(page, snapshot, damage, async () => {
          await expect(progress).toContainText('Connection lost');
          await expect(start).toBeDisabled();
          await expect(page.locator('#passenger-calls tr')).toHaveCount(5);
        });
        await expect(progress).toHaveText('Ready to start');
        await expect(start).toBeEnabled();
      }
      expect((await live.state()).status).toBe('ready');
      expect(errors).toEqual([]);
    } finally {
      await live.close();
    }
  });

test('brake proof cannot come from the wrong train, a future sample or an incomplete withdrawal',
  async ({ page: tv, context }) => {
    const cab = await context.newPage();
    const live = await launchMaryport({ args: ['--brake-test-drill'], tickMs: 100 });
    try {
      await Promise.all([visit(tv, live.origin + '/tv'), visit(cab, live.origin + '/cab')]);
      await cab.getByRole('button', { name: 'Start brake-test drill' }).click();
      const status = tv.locator('#brake-status');
      await expect(status).toHaveText('Awaiting application', { timeout: 22000 });
      const snapshot = await live.state();
      const proof = frame => frame.state.brake_test;
      for (const damage of [
        frame => { delete frame.state.brake_test; },
        frame => { proof(frame).locomotive = 'passenger'; },
        frame => { proof(frame).started_tick = frame.state.railway.tick + 1; },
        frame => { proof(frame).withdrawn = true; },
        frame => { Object.assign(proof(frame), { stage: 'passed', sample_id: 2, passed_tick: frame.state.railway.tick + 1 }); },
        frame => { Object.assign(proof(frame), { stage: 'passed', sample_id: 1, passed_tick: frame.state.railway.tick }); },
      ]) {
        await show(tv, snapshot, damage, async () => {
          await expect(status).toHaveText('Feedback unavailable');
          await expect(tv.locator('#brake-lock')).toHaveText('Check live feedback');
          await expect(tv.locator('#brake-steps [data-confirmed]')).toHaveCount(0);
          await expect(tv.locator('#brake-caption')).toBeHidden();
        });
        await expect(status).toHaveText('Awaiting application');
      }
      const held = await live.state();
      expect(proof(held)).toEqual(proof(snapshot));
      expect(held.state.railway.locks['point:xo3-yard'].locomotive).toBe('shunter');
    } finally {
      await live.close();
    }
  });
