import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { mkdir, mkdtemp, readFile, writeFile } from 'node:fs/promises';
import { join, resolve } from 'node:path';
import { createInterface } from 'node:readline';
import { fileURLToPath } from 'node:url';
import assert from 'node:assert/strict';

// Launch only the dedicated build. This driver never opens an installed app or a real project.
const root = fileURLToPath(new URL('../../', import.meta.url));
const platform = process.platform;
assert.ok(['win32', 'darwin'].includes(platform), 'A visible desktop is required');
const binary = resolve(root, 'src-tauri/target/release', platform === 'darwin'
  ? 'bundle/macos/ZoneCode Lifecycle Probe.app/Contents/MacOS/zonecode' : 'zonecode.exe');
const output = join(root, 'test-results');
await mkdir(output, { recursive: true });
const cwd = await mkdtemp(join(output, 'project-preview-'));
console.log('Evidence:', cwd);
const app = spawn(binary, [], { cwd, stdio: ['ignore', 'pipe', 'inherit'], timeout: 70000,
  env: { ...process.env, ZONECODE_PROJECT_PREVIEW: '1', ZONECODE_PROBE_MCP_EXIT: '0' } });
const closed = once(app, 'close');
const events = [];
for await (const line of createInterface({ input: app.stdout })) {
  if (!line.startsWith('ZC_SITE ')) continue;
  events.push(line.slice(8));
  console.log(line);
}
const result = await closed;
await writeFile(join(cwd, 'observations.json'), JSON.stringify({ platform, events, result }, null, 2) + '\n');
assert.deepEqual(result, [0, null]);
assert.equal(events.at(-1), 'PASS', 'Native preview incomplete. Check visibility and the recorded stage.');
const png = await readFile(join(cwd, 'project-open.png'));
assert.equal(png.subarray(0, 8).toString('hex'), '89504e470d0a1a0a');
assert.ok(png.readUInt32BE(16) >= 360 && png.readUInt32BE(20) >= 450);
