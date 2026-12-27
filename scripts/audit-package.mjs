// Audit a local test package. Never install, launch, upload or sign here.
import { verifyMacSignature } from './mac-signing.mjs';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { copyFileSync, existsSync, lstatSync, mkdirSync, mkdtempSync, readFileSync, realpathSync,
  renameSync, rmSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { buildRecord, checkFrontend, fileHash, inspectBytes, inventory, json, macApp, receipt,
  release, resources, resourceFiles, windowsInstaller } from './package-policy.mjs';

process.chdir(fileURLToPath(new URL('../', import.meta.url)));
const mac = process.platform === 'darwin';
assert((mac || process.platform === 'win32') && ['arm64', 'x64'].includes(process.arch));
assert.equal(process.argv.length, 2, 'No arbitrary package paths or config overrides');
const platform = `${mac ? 'macos' : 'windows'}-${process.arch}`;
const { version } = json('package.json');
assert.match(version, /^\d+\.\d+\.\d+$/);
const config = json('src-tauri/tauri.conf.json');
assert.equal(config.identifier, 'dev.zonecode.desktop');
assert.deepEqual(config.bundle.resources, resources);
assert(readFileSync('TEST_BUILD.txt', 'utf8').includes('NOT SIGNED FOR DISTRIBUTION'));
const record = buildRecord();
assert.deepEqual(record, json(receipt), 'Stale inputs, frontend or native product. Rerun npm run package:test.');
const frontend = checkFrontend();
const mode = mac && record.developmentCertificate ? 'TEST-SELF-SIGNED' : 'TEST-UNSIGNED';
const artifact = `ZoneCode-${version}-${platform}-${mode}.${mac ? 'zip' : 'exe'}`;
const bundled = resourceFiles();
const resourceNames = Object.values(bundled);

function run(program, args, allowed = [0]) {
  const result = spawnSync(program, args, { encoding: 'utf8', windowsHide: true, timeout: 120000 });
  assert(!result.error && allowed.includes(result.status), `Required check failed: ${program.split(/[\\/]/).pop()} (${result.status})`);
  return { status: result.status, out: result.stdout.trim(), err: result.stderr.trim() };
}
function matchResources(folder) {
  for (const [source, name] of Object.entries(bundled)) {
    assert.equal(fileHash(join(folder, name)), fileHash(join('src-tauri', source)), `Resource mismatch: ${name}`);
  }
}
function signature(app) {
  verifyMacSignature(app, record.developmentCertificate, scratch);
  const { err } = run('/usr/bin/codesign', ['-dv', '--verbose=4', app]);
  assert(/^TeamIdentifier=not set$/m.test(err), 'Publisher identities are not allowed for test builds');
  if (record.developmentCertificate) {
    assert(/^Signature size=\d+$/m.test(err), 'Missing self-signed signature');
  } else {
    assert(/^Signature=adhoc$/m.test(err) && !/^Authority=/m.test(err), 'Expected an ad hoc signature');
  }
  assert(/^Identifier=dev\.zonecode\.desktop$/m.test(err), 'Unexpected signing identifier');
}
function auditMac(output, unpack) {
  const expected = ['Contents/Info.plist', 'Contents/MacOS/zonecode', 'Contents/Resources/icon.icns',
    'Contents/_CodeSignature/CodeResources', ...resourceNames.map(n => `Contents/Resources/${n}`)];
  const payload = inventory(macApp, expected);
  matchResources(join(macApp, 'Contents/Resources'));
  assert.equal(fileHash(join(macApp, 'Contents/Resources/icon.icns')), fileHash('src-tauri/icons/icon.icns'));
  const info = JSON.parse(run('/usr/bin/plutil', ['-convert', 'json', '-o', '-', join(macApp, 'Contents/Info.plist')]).out);
  assert.equal(info.CFBundleIdentifier, config.identifier);
  assert.equal(info.CFBundleExecutable, 'zonecode');
  assert.equal(info.CFBundleShortVersionString, version);
  assert.equal(info.CFBundleVersion, version);
  // Without these, macOS shows its own menus and dialogs in English.
  assert.deepEqual(info.CFBundleLocalizations, ['en', 'zh-Hans', 'zh-Hant', 'ja', 'ko', 'fr', 'de']);
  assert.equal(info.LSMinimumSystemVersion, config.bundle.macOS.minimumSystemVersion);
  assert.equal(run('/usr/bin/lipo', ['-archs', join(macApp, 'Contents/MacOS/zonecode')]).out,
    process.arch === 'arm64' ? 'arm64' : 'x86_64');
  signature(macApp);
  run('/usr/bin/ditto', ['-c', '-k', '--norsrc', '--noextattr', '--noacl', '--keepParent', macApp, output]);
  const entries = run('/usr/bin/unzip', ['-Z1', output]).out.split('\n');
  const allowed = expected.map(n => `ZoneCode.app/${n}`);
  assert.equal(new Set(entries).size, entries.length, 'Duplicate archive entry');
  assert(entries.every(n => n.endsWith('/') ? allowed.some(path => path.startsWith(n)) : allowed.includes(n)),
    'Unexpected ZIP content');
  run('/usr/bin/ditto', ['-x', '-k', output, unpack]);
  const app = join(unpack, 'ZoneCode.app');
  assert.deepEqual(inventory(app, expected), payload, 'Archive round trip mismatch');
  signature(app);
  const policy = run('/usr/sbin/spctl', ['--assess', '--type', 'execute', '--verbose', app], [0, 3]);
  if (policy.status !== 0) assert(/rejected/i.test(policy.err + policy.out), 'Assessment inconclusive');
  const identity = record.developmentCertificate
    ? { kind: 'self-signed-development', certificateSha256: record.developmentCertificate }
    : { kind: 'adhoc' };
  return { payload, signature: { ...identity, team: null, strictVerification: true, notarized: false,
    gatekeeper: policy.status === 0 ? 'accepted locally' : 'rejected', assessmentExit: policy.status } };
}

// Inspect the actual NSIS contents with a locally installed 7-Zip, never by running the EXE.
function auditWindows(output, unpack) {
  const sevenZip = join(process.env.ProgramFiles, '7-Zip', '7z.exe');
  const shell = join(process.env.SystemRoot, 'System32', 'WindowsPowerShell', 'v1.0', 'powershell.exe');
  const exe = `${release}/zonecode.exe`;
  for (const file of [exe, windowsInstaller]) {
    assert(lstatSync(file).isFile());
    inspectBytes(readFileSync(file), 'Windows executable');
    const command = `$ErrorActionPreference='Stop'; (Get-AuthenticodeSignature -LiteralPath '${file}').Status.ToString()`;
    assert.equal(run(shell, ['-NoProfile', '-NonInteractive', '-Command', command]).out, 'NotSigned');
  }
  copyFileSync(windowsInstaller, output);
  assert.equal(fileHash(output), record.installer);
  const listing = run(sevenZip, ['l', '-ba', '-slt', output]).out;
  const names = Array.from(listing.matchAll(/^Path = (.+)$/gm), m => m[1].replaceAll('\\', '/'));
  const expected = ['zonecode.exe', ...resourceNames];
  // Toolchain-generated helpers are still inventoried. Fail closed on a new helper or alternative layout.
  const helpers = ['uninstall.exe', '$PLUGINSDIR/nsDialogs.dll', '$PLUGINSDIR/nsis_tauri_utils.dll',
    '$PLUGINSDIR/System.dll', '$PLUGINSDIR/inetc.dll', '$PLUGINSDIR/nsExec.dll', '$PLUGINSDIR/StartMenu.dll',
    '$PLUGINSDIR/nsisunz.dll', '$PLUGINSDIR/modern-wizard.bmp', '$PLUGINSDIR/modern-header.bmp'];
  assert(names.length && new Set(names).size === names.length && names.every(n => expected.includes(n) || helpers.includes(n)),
    'Unknown NSIS layout. Review generated entries before changing the allowlist.');
  run(sevenZip, ['x', '-y', `-o${unpack}`, output]);
  const payload = inventory(unpack, [...expected, ...helpers.filter(n => names.includes(n))]);
  matchResources(unpack);
  assert.equal(fileHash(join(unpack, 'zonecode.exe')), record.executable, 'NSIS app differs from native build');
  return { payload, signature: { installer: 'NotSigned', executable: 'NotSigned' } };
}

const head = run('git', ['rev-parse', '--verify', 'HEAD']).out;
assert.match(head, /^[a-f0-9]{40,64}$/);
const dirty = !!run('git', ['status', '--porcelain', '--untracked-files=normal']).out;
const parent = 'test-packages';
mkdirSync(parent, { recursive: true });
assert(lstatSync(parent).isDirectory() && realpathSync(parent) === resolve(parent));
const scratch = mkdtempSync(join(parent, '.audit-'));
try {
  const stage = join(scratch, 'result');
  const unpack = join(scratch, 'unpacked');
  mkdirSync(stage);
  mkdirSync(unpack);
  const output = join(stage, artifact);
  const native = (mac ? auditMac : auditWindows)(output, unpack);
  const manifest = {
    product: 'ZoneCode', version, platform, status: 'INTERNAL TEST ONLY — NO PUBLISHER SIGNATURE',
    source: { baseCommit: head, dirty, buildInputsSha256: record.inputs,
      locks: { 'package-lock.json': fileHash('package-lock.json'), 'src-tauri/Cargo.lock': fileHash('src-tauri/Cargo.lock') },
      node: process.version, rust: run('rustc', ['-V']).out, auditScriptSha256: fileHash('scripts/audit-package.mjs') },
    artifact: { path: artifact, bytes: lstatSync(output).size, sha256: fileHash(output) },
    ...native, frontend,
  };
  assert.deepEqual(buildRecord(), record, 'Build changed during audit');
  copyFileSync('TEST_BUILD.txt', join(stage, 'TEST_BUILD.txt'));
  writeFileSync(join(stage, 'manifest.json'), JSON.stringify(manifest, null, 2) + '\n', { flag: 'wx' });
  const expected = [artifact, 'TEST_BUILD.txt', 'manifest.json'];
  const files = inventory(stage, expected);
  const destination = join(parent, platform, manifest.artifact.sha256);
  const folder = join(parent, platform);
  mkdirSync(folder, { recursive: true });
  assert(lstatSync(folder).isDirectory());
  if (existsSync(destination)) assert.deepEqual(inventory(destination, expected), files, 'Existing audit differs; no files replaced');
  else renameSync(stage, destination);
  console.log(`${manifest.status}\n${destination}\n${manifest.artifact.bytes} bytes, ${native.payload.length} native files, ${frontend.length} frontend files`);
  console.log(JSON.stringify(native.signature));
  if (dirty) console.warn('Candidate working tree, not a build from the base commit alone.');
} finally {
  rmSync(scratch, { recursive: true, force: true });
}
