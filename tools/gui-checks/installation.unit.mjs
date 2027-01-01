import assert from 'node:assert/strict';
import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';

test.beforeEach(t => {
  for (const key of ['MARYPORT_GUI_ROOT', 'MARYPORT_GUI_BINARY', 'MARYPORT_GUI_DISPLAY']) {
    const value = process.env[key];
    delete process.env[key];
    t.after(() => {
      if (value === undefined) delete process.env[key];
      else process.env[key] = value;
    });
  }
});

test('installed binary and TV paths resolve operator inputs in their own installation', async t => {
  const root = await mkdtemp(join(tmpdir(), 'maryport-'));
  t.after(() => rm(root, { recursive: true, force: true }));
  process.env.MARYPORT_GUI_BINARY = join(root, 'target/release/model-railway-control');
  process.env.MARYPORT_GUI_DISPLAY = join(root, 'target/tv-display/index.html');
  const { controllerOptions } = await import('./support.mjs');
  assert.equal(controllerOptions.cwd, root, 'A missing braking profile would be read from the checkout');
});

test('an explicit installation refuses a display from another tree', async () => {
  process.env.MARYPORT_GUI_ROOT = '/installation';
  process.env.MARYPORT_GUI_BINARY = '/installation/target/release/model-railway-control';
  process.env.MARYPORT_GUI_DISPLAY = '/other/target/tv-display/index.html';
  await assert.rejects(import('./support.mjs?mixed'), /installation/);
});
