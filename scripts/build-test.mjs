// This entry point only makes local test builds. There is deliberately no publish mode.
import { spawnSync } from 'node:child_process';
import { homedir } from 'node:os';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { readFileSync, realpathSync, existsSync, rmSync, writeFileSync } from 'node:fs';
import { developmentPin, signingArgs, verifyMacSignature } from './mac-signing.mjs';
import { buildInputs, buildRecord, json, macApp, receipt, release, resources } from './package-policy.mjs';
import assert from 'node:assert/strict';

const root = realpathSync(fileURLToPath(new URL('../', import.meta.url)));
assert(['darwin','win32'].includes(process.platform), 'Use a native macOS or Windows build host.');
assert.equal(process.argv.length, 2, 'This command does not accept extra flags, configs or probe features.');
process.chdir(root);
assert(['arm64','x64'].includes(process.arch), 'Use native arm64 or x64 Node and Rust.');
assert.deepEqual(json('src-tauri/tauri.conf.json').bundle.resources, resources);
const inputs = buildInputs();
const pin = process.platform === 'darwin' ? developmentPin(root) : null;
const signer = process.platform === 'darwin' ? signingArgs(pin) : [];
rmSync(receipt, { force: true });
const env = { ...process.env };
// Never pick up a distribution identity, upload credentials or foreign compiler flags from the build shell.
for (const key of Object.keys(env)) {
  if (/^(APPLE_|TAURI_SIGNING_|TAURI_PRIVATE_KEY|TAURI_CONFIG$|WINDOWS_CERTIFICATE|CSC_)/i.test(key)) delete env[key];
}
for (const name of ['RUSTFLAGS','CARGO_ENCODED_RUSTFLAGS','CARGO_TARGET_DIR','CARGO_BUILD_TARGET','RUSTC_WRAPPER']) {
  assert(!env[name], `Unset ${name} before building the test package.`);
}
const cargo = resolve(env.CARGO_HOME || join(homedir(), '.cargo'));
const paths = new Map([[homedir(), '/local-home'], [cargo, '/cargo-home'], [root, '/zonecode']]);
if (env.RUSTUP_HOME) paths.set(resolve(env.RUSTUP_HOME), '/rustup');
const flags = [];
for (const [path, alias] of paths) {
  for (const from of new Set([path, ...(existsSync(path) ? [realpathSync(path)] : [])])) {
    assert(!from.includes('\x1f') && !from.includes('='), 'Use a build path without control characters or equals signs.');
    flags.push(`--remap-path-prefix=${from}=${alias}`);
  }
}
env.CARGO_ENCODED_RUSTFLAGS = flags.join('\x1f');
function run(program, args) {
  const child = spawnSync(program, args, { cwd: root, env, stdio: 'inherit', windowsHide: true });
  if (child.error) throw child.error;
  if (child.status !== 0) process.exit(child.status ?? 1);
}
assert(readFileSync(join(root,'TEST_BUILD.txt'),'utf8').includes('NOT SIGNED FOR DISTRIBUTION'));
console.log('TEST ONLY — no publisher signature, notarization, upload or release.');
run(process.execPath, [join(root,'node_modules/@tauri-apps/cli/tauri.js'), 'build', '--no-sign', '--', '--locked']);
if (process.platform === 'darwin') {
  // Only this checkout's pinned, self-signed identity may replace ad hoc signing.
  const app = join(root, macApp);
  assert.equal(realpathSync(app), app);
  assert.equal(readFileSync(join(app,'Contents/Resources/TEST_BUILD.txt'),'utf8'),readFileSync(join(root,'TEST_BUILD.txt'),'utf8'));
  assert.equal(developmentPin(root), pin, 'Development signing pin changed during build');
  assert.equal(json('src-tauri/tauri.conf.json').identifier, 'dev.zonecode.desktop');
  console.log(pin ? 'Signing with pinned ZoneCode Development identity.' : 'No development pin configured: ad hoc signature only.');
  run('/usr/bin/codesign', ['--force', ...signer, '--timestamp=none', app]);
  verifyMacSignature(app, pin, release);
}
const record = buildRecord();
assert.equal(record.inputs, inputs, 'Build inputs changed during compilation. Rebuild before auditing.');
writeFileSync(receipt, JSON.stringify(record) + '\n', { flag: 'wx', mode: 0o600 });
