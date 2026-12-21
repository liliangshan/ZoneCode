import assert from 'node:assert/strict';
import { spawn, execFile } from 'node:child_process';
import { once } from 'node:events';
import { mkdir, mkdtemp, readFile, writeFile } from 'node:fs/promises';
import { join, resolve } from 'node:path';
import { createInterface } from 'node:readline';
import { setTimeout as delay } from 'node:timers/promises';
import { fileURLToPath } from 'node:url';
import { promisify } from 'node:util';

const exec = promisify(execFile);
const here = fileURLToPath(new URL('.', import.meta.url));
const root = resolve(here, '../..');
const mac = process.platform === 'darwin';
assert.ok(mac || process.platform === 'win32', 'A visible macOS or Windows desktop is required');
const binary = join(root, 'src-tauri/target/release', mac
  ? 'bundle/macos/ZoneCode Preview Probe.app/Contents/MacOS/zonecode' : 'zonecode.exe');
const results = join(root, 'test-results');
await mkdir(results, { recursive: true });
const dir = await mkdtemp(join(results, 'preview-'));
console.log(`Evidence: ${dir}`);
const capture = join(dir, 'capture');
if (mac) await exec('swiftc', [join(here, 'capture.swift'), '-o', capture]);

/** Only capture the application window identified by this child PID. No browser fallback. */
async function screenshot(pid, name) {
  const file = join(dir, `${name}.png`);
  // Let the compositor present the frame following the observed DOM update.
  await delay(250);
  const { stdout } = await exec(mac ? capture : 'powershell.exe', mac
    ? [String(pid), file]
    : ['-NoProfile', '-NonInteractive', '-File', join(here, 'capture.ps1'), String(pid), file],
  { timeout: 12000 });
  const windowId = stdout.trim();
  assert.match(windowId, /^[1-9]\d*$/);
  const png = await readFile(file);
  assert.equal(png.subarray(0, 8).toString('hex'), '89504e470d0a1a0a');
  assert.ok(png.readUInt32BE(16) >= 1000 && png.readUInt32BE(20) >= 600, 'Incomplete test window');
  return windowId;
}

const steps = ['desktop', 'before', 'open', 'closed', 'restored'];
const frames = [];
const child = spawn(binary, ['--verify-page'], {
  cwd: dir, stdio: ['pipe', 'pipe', 'inherit'], timeout: 90000,
});
const closed = once(child, 'close');
// Preserve the native failure reason even if visibility prevents the first checkpoint.
child.stdin.on('error', error => {
  if (error.code !== 'EPIPE') console.error(error.message);
});
try {
  for await (const line of createInterface({ input: child.stdout, crlfDelay: Infinity })) {
    if (!line.startsWith('ZC_PREVIEW ')) continue;
    const frame = JSON.parse(line.slice('ZC_PREVIEW '.length));
    assert.equal(frame.step, steps[frames.length]);
    const { page, note, visible, errors } = frame.state;
    assert.equal(visible, true);
    assert.match(page, /^[0-9a-f]{24}$/);
    assert.match(note, /^zc-\d+-\d+$/);
    assert.deepEqual(errors, [`preview-check:${page}`]);
    frame.windowId = await screenshot(child.pid, frame.step);
    if (frames.length) {
      assert.equal(frame.windowId, frames[0].windowId);
      assert.equal(page, frames[0].state.page);
      assert.equal(note, frames[0].state.note);
    }
    frames.push(frame);
    console.log(JSON.stringify(frame));
    await writeFile(join(dir, 'observations.json'), JSON.stringify(frames, null, 2) + '\n');
    child.stdin.write(frame.step + '\n');
  }
  assert.deepEqual(await closed, [0, null]);
  assert.deepEqual(frames.map(frame => frame.step), steps);
  assert.deepEqual(frames.map(frame => frame.state.width), [760, 360, 360, 360, 760]);
  assert.deepEqual(frames.map(frame => frame.state.drawer), [false, false, true, false, false]);
  assert.notDeepEqual(await readFile(join(dir, 'before.png')), await readFile(join(dir, 'open.png')));
  assert.notDeepEqual(await readFile(join(dir, 'closed.png')), await readFile(join(dir, 'open.png')));
  console.log('PASS: one visible window, one document, five captures');
} finally {
  if (child.exitCode === null && child.signalCode === null) child.kill();
  await closed;
}
