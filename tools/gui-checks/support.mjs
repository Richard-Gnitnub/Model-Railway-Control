import { execFile, spawn } from 'node:child_process';
import { once } from 'node:events';
import { access, readFile } from 'node:fs/promises';
import { networkInterfaces } from 'node:os';
import { resolve } from 'node:path';
import { createInterface } from 'node:readline';
import { fileURLToPath } from 'node:url';
import { setTimeout as delay } from 'node:timers/promises';
import { promisify } from 'node:util';

const repository = fileURLToPath(new URL('../../', import.meta.url));
const { MARYPORT_GUI_ROOT: root, MARYPORT_GUI_BINARY: binary, MARYPORT_GUI_DISPLAY: display } = process.env;
const installed = root ? resolve(root) : (binary || display) && resolve(binary || display, '../../..');
const target = installed ? resolve(installed, 'target') : resolve(repository, process.env.CARGO_TARGET_DIR ?? 'target');
export const controllerOptions = installed
  ? { cwd: installed, env: { HOME: resolve(installed, '../maryport-home'), PATH: '' } }
  : { cwd: repository };
export const binaryPath = resolve(target, 'release/model-railway-control');
export const displayPath = resolve(target, 'tv-display/index.html');
if ((binary && resolve(binary) !== binaryPath) || (display && resolve(display) !== displayPath)) {
  throw new Error('The controller and display must belong to the same installation.');
}

export async function replayDownload(path) {
  const bytes = await readFile(path);
  const { stdout } = await promisify(execFile)(binaryPath, ['replay', path], {
    ...controllerOptions, encoding: 'buffer', maxBuffer: bytes.length + 1,
  });
  if (!stdout.equals(bytes)) throw new Error('Replay differs from the downloaded recording.');
  return bytes;
}

function isPrivateV4(address) {
  const [first, second] = address.split('.').map(Number);
  return first === 10 || (first === 172 && second >= 16 && second <= 31)
    || (first === 192 && second === 168);
}

function operatorAddress() {
  const address = Object.values(networkInterfaces()).flat().find((entry) =>
    entry?.family === 'IPv4' && !entry.internal && isPrivateV4(entry.address));
  const host = process.env.MARYPORT_GUI_OPERATOR_IP ?? address?.address;
  if (!host) throw new Error('The paired phone checks need a private IPv4 interface.');
  return host;
}

export async function launchMaryport({
  args = [], tickMs = 450, operator = false, checkpoint, recover = false, withrottle = false,
} = {}) {
  await Promise.all([access(binaryPath), access(displayPath)]);
  const options = ['serve-maryport', displayPath, '127.0.0.1:0', String(tickMs)];
  if (withrottle) options.push('127.0.0.1:0');
  if (operator) options.push('--operator-station', `${operatorAddress()}:0`);
  if (checkpoint) options.push(recover ? '--checkpoint' : '--new-checkpoint', checkpoint);
  const child = spawn(binaryPath, [...options, ...args], { ...controllerOptions, stdio: ['ignore', 'pipe', 'pipe'] });
  const lines = createInterface({input: child.stdout});
  const log = [];
  child.stderr.setEncoding('utf-8').on('data', (data) => log.push(data));
  let origin;
  let operatorOrigin;
  let throttlePort;
  const ready = new Promise((accept, reject) => {
    lines.on('line', (line) => {
      log.push(line);
      if (line.startsWith('Live Maryport at ')) origin = line.slice('Live Maryport at '.length);
      if (line.startsWith('Phone operator station at ')) operatorOrigin = line.slice('Phone operator station at '.length);
      const listener = line.match(/^WiThrottle listening on 127\.0\.0\.1:(\d+)$/);
      if (listener) throttlePort = Number(listener[1]);
      if (origin && (!operator || operatorOrigin) && (!withrottle || throttlePort)) accept();
    });
    child.once('error', reject);
    child.once('close', (status, signal) => reject(new Error(
      `Maryport exited before serving (${status ?? signal}). ${log.join('\n')}`,
    )));
  });

  async function close() {
    if (child.pid && child.exitCode === null && child.signalCode === null) {
      const exited = once(child, 'exit');
      child.kill();
      const didExit = await Promise.race([exited.then(() => true), delay(2000, false, {ref: false})]);
      if (!didExit) {
        child.kill('SIGKILL');
        await exited;
      }
    }
    lines.close();
  }

  const timeout = setTimeout(() => child.kill('SIGKILL'), 10000);
  try {
    await ready;
  } catch (error) {
    await close();
    throw error;
  } finally {
    clearTimeout(timeout);
  }

  return {
    origin,
    operatorOrigin,
    throttlePort,
    async state() {
      const response = await fetch(`${origin}/api/state`, {signal: AbortSignal.timeout(4000)});
      if (!response.ok) throw new Error(`Maryport state returned HTTP ${response.status}.`);
      return response.json();
    },
    close,
  };
}
