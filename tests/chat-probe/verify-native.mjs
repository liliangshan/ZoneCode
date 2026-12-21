import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import assert from 'node:assert/strict';

// Launch the packaged macOS application or the Windows release executable, never a dev server.
const target = process.platform === 'darwin'
  ? 'bundle/macos/ZoneCode Chat Probe.app/Contents/MacOS/zonecode'
  : process.platform === 'win32' ? 'zonecode.exe' : 'zonecode';
const executable = fileURLToPath(new URL(`../../src-tauri/target/release/${target}`, import.meta.url));
const run = spawnSync(executable, ['--verify-chat'], { encoding: 'utf8', timeout: 60000 });
process.stdout.write(run.stdout ?? '');
process.stderr.write(run.stderr ?? '');
if (run.error) throw run.error;
assert.equal(run.status, 0, `The native chat probe failed: ${run.signal ?? run.status}`);
const line = run.stdout.split(/\r?\n/).find(value => value.startsWith('ZC_CHAT '));
assert.ok(line, 'Missing native verification report');
assert.deepEqual(JSON.parse(line.slice(8)), { passed: true, dom: 'ok', mounts: 3, stops: 1, unmounted: true });
