import { expect, test, visit } from './coverage-fixture.mjs';
import { launchMaryport } from './support.mjs';

// A train may cover the exact foot of a signal. Observe the lines the
// canvas strokes before it paints the train, including both shared posts.
function recordStems() {
  const ctx = CanvasRenderingContext2D.prototype;
  const { clearRect, moveTo, lineTo, stroke } = ctx;
  let start, end;
  ctx.clearRect = function (...args) {
    if (this.canvas.id === 'diagram') window.stems = [];
    return clearRect.apply(this, args);
  };
  ctx.moveTo = function (x, y) {
    start = [x, y];
    return moveTo.call(this, x, y);
  };
  ctx.lineTo = function (x, y) {
    end = [x, y];
    return lineTo.call(this, x, y);
  };
  ctx.stroke = function (...args) {
    if (this.canvas.id === 'diagram' && this.lineWidth === 2
        && ['#55717c', '#7996a7'].includes(this.strokeStyle)) {
      window.stems.push({ start, end });
    }
    return stroke.apply(this, args);
  };
}

test('R13 Study C anchors all twelve signals to the rail at the passing point', async ({ page }) => {
  // The reference polylines run A to B. Use the physical approach ends
  // independently of the screen layout and the live signal metadata.
  await page.goto(new URL('../tv-display/maryport-r13.svg', import.meta.url).href);
  const posts = await page.evaluate(() => [
    ['up-north', 0, 'ms14'],
    ['up-west', 0, 'ms18'],
    ['down-platform', 0, 'platform-up'],
    ['down-west', 1, 'down-circuit'],
    ['down-platform', 1, 'ms47'],
    ['down-east', 3200 / 4763, 'ms48'],
    ['up-east', 0, 'up-lift-out'],
    ['down-north', 1, 'down-lift-out'],
    ['up-east', 1, 'disc-32', 'workington-shunt'],
    ['goods-siding', 1, 'goods-exit', 'disc-33'],
  ].map(([block, fraction, ...heads]) => {
    const rail = document.getElementById(block);
    const { x, y } = rail.getPointAtLength(rail.getTotalLength() * fraction);
    return { heads, x, y };
  }));
  await page.addInitScript(recordStems);
  const live = await launchMaryport({ args: ['--r13-study-c'] });
  try {
    for (const [view, width, height] of [['cab', 1280, 800], ['tv', 1366, 768], ['tv', 1920, 1080]]) {
      await page.setViewportSize({ width, height });
      await visit(page, live.origin + '/' + view);
      await expect(page.locator('#signal-targets button')).toHaveCount(12);
      const missing = await page.locator('#diagram').evaluate((canvas, posts) => {
        const map = canvas.getBoundingClientRect();
        const scale = Math.min((map.width - 48) / 3340, (map.height - 32) / 2750);
        return posts.filter(({ x, y, heads }) => {
          const px = map.width / 2 + (x - 1670) * scale;
          const py = map.height / 2 + (y - 1375) * scale;
          return !window.stems.some(({ start, end }) =>
            Math.hypot(start[0] - px, start[1] - py) < 0.5 && heads.every(id => {
              const box = document.querySelector('[data-head="' + id + '"]').getBoundingClientRect();
              const [u, v] = [map.left + end[0], map.top + end[1]];
              return u >= box.left - .5 && u <= box.right + .5
                && v >= box.top - .5 && v <= box.bottom + .5;
            }));
        });
      }, posts);
      expect(missing, view + ' ' + width).toEqual([]);
    }
  } finally {
    await live.close();
  }
});
