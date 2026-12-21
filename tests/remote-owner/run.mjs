import { execFileSync, spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { access, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

// Optional integration only. The normal desktop build never imports the controller.
const server = process.env.ZONECODE_CONTROL_DIR;
if (!server) throw new Error('Set ZONECODE_CONTROL_DIR to the local controller Go module (server directory).');
const cwd = resolve(server);
const control = join(cwd, 'internal', 'control');
const photos = process.argv.includes('--photos');
const cross = process.argv.includes('--cross') || photos;
const reports = process.argv.includes('--reports');
const reconnect = process.argv.includes('--reconnect');
const office = process.argv.includes('--office') || reconnect || cross || reports;
const testName = reports ? 'TestZoneCodeReports' : cross ? 'TestZoneCodeCross' : reconnect ? 'TestZoneCodeReconnect' : office ? 'TestZoneCodeOffice' : 'TestZoneCodeDirectoryOwnership';
const probe = reports ? 'reports' : cross ? 'cross' : reconnect ? 'reconnect' : office ? 'office' : 'ownership';
const source = fileURLToPath(new URL(`${probe}_test.go`, import.meta.url));
const target = join(control, `zonecode_${probe}_probe_test.go`);
const manifest = await readFile(join(cwd, 'go.mod'), 'utf8');
if (!/^module lls\.dev\/remote-workspace\s*$/m.test(manifest)) throw new Error('Unexpected Go module');
await access(join(control, 'control_test.go'));
try {
  await access(target);
  throw new Error('Refusing to shadow an existing controller test');
} catch (error) {
  if (error.code !== 'ENOENT') throw error;
}
const scratch = await mkdtemp(join(tmpdir(), 'zonecode-owner-'));
try {
  const overlay = join(scratch, 'overlay.json');
  await writeFile(overlay, JSON.stringify({ Replace: { [target]: source } }));
  const env = { PATH: process.env.PATH, HOME: scratch, TMPDIR: scratch, TEMP: scratch, TMP: scratch,
    GOWORK: 'off', GOENV: 'off', GOPROXY: 'off', GOTOOLCHAIN: 'local', GOTELEMETRY: 'off' };
  if (photos) env.ZONECODE_PHOTO_CHECK = '1';
  if (process.platform === 'win32') env.SystemRoot = process.env.SystemRoot;
  for (const name of ['GOCACHE', 'GOMODCACHE']) {
    env[name] = execFileSync('go', ['env', name], { cwd, encoding: 'utf8' }).trim();
  }
  for (const file of ['socket.go', 'live_status.go', 'remote_queue.go', 'http.go']) {
    const hash = createHash('sha256').update(await readFile(join(control, file))).digest('hex');
    console.log(`${file} ${hash}`);
  }
  if (office) {
    // Build the native test client here, not from the controller tree. Pass no developer environment to Go.
    const report = execFileSync('cargo', ['test', '--locked', '--manifest-path', 'src-tauri/Cargo.toml',
      '--lib', '--no-run', '--message-format=json'], { encoding: 'utf8', maxBuffer: 16 * 1024 * 1024 });
    const binary = report.trim().split('\n').map(line => JSON.parse(line)).find(row =>
      row.reason === 'compiler-artifact' && row.target.name === 'zonecode' && row.profile.test && row.executable);
    if (!binary) throw new Error('Missing native test client');
    env.ZONECODE_OFFICE_TEST_BINARY = binary.executable;
  }
  const result = spawnSync('go', ['test', '-mod=readonly', `-overlay=${overlay}`, '-race',
    '-count=1', '-timeout=60s', '-v', `-run=^${testName}$`, './internal/control'],
  { cwd, env, encoding: 'utf8', timeout: 180000 });
  process.stdout.write(result.stdout ?? '');
  process.stderr.write(result.stderr ?? '');
  if (result.error) throw result.error;
  if (process.argv.includes('--require-persistent') && result.stdout.includes('GAP:')) {
    throw new Error('M5.2 blocked: directory owner not proven across disconnect; dispatch stays disabled');
  }
  if (result.status !== 0 || !result.stdout.includes(`--- PASS: ${testName} (`)) {
    throw new Error(`${testName} integration did not pass`);
  }
} finally {
  await rm(scratch, { recursive: true, force: true });
}
