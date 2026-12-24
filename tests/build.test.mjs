import assert from 'node:assert/strict';
import { linkSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { checkVersion } from '../scripts/check-version.mjs';
import { developmentPin, signingArgs } from '../scripts/mac-signing.mjs';
import { hash, inspectBytes, inventory, resources, resourceFiles } from '../scripts/package-policy.mjs';
import { test } from 'node:test';
import { chatAssets } from '../packages/chat-ui/assets.js';

test('chat resources use scoped queries, container dimensions and a complete offline palette', () => {
  const resource = name => readFileSync(new URL(`../packages/chat-ui/legacy/${name}`, import.meta.url), 'utf8');
  assert.ok(chatAssets.includes('taskHistory.js'));
  assert.match(resource('index.html'), /\{\{taskHistoryScriptUri\}\}[\s\S]*\{\{taskQueueScriptUri\}\}/);
  const theme = resource('theme.css');
  const tokens = new Set();
  for (const name of chatAssets) {
    if (name === 'theme.css' || !/\.(css|js)$/.test(name)) continue;
    const text = resource(name);
    for (const token of text.match(/--vscode-[\w-]+/g) ?? []) tokens.add(token);
    if (name.endsWith('.css')) {
      assert.doesNotMatch(text, /@media\s*\((?:min|max)-(?:width|height)|\d+d?v[hw]\b/, name);
    } else {
      assert.doesNotMatch(text, /document\.(?:querySelector|getElementById|body\.append|addEventListener)\b/, name);
    }
  }
  for (const token of tokens) assert.ok(theme.includes(`${token}:`), `Missing palette token ${token}`);
});

/** Load a repository manifest relative to this suite, independently of the working directory. */
function json(file) {
  return JSON.parse(readFileSync(new URL(`../${file}`, import.meta.url), 'utf8'));
}

test('both desktop targets bundle the frontend from this repository', () => {
  const config = json('src-tauri/tauri.conf.json');
  assert.equal(config.build.frontendDist, '../dist');
  assert.deepEqual(json('src-tauri/tauri.macos.conf.json').bundle.targets, ['app']);
  const windows = json('src-tauri/tauri.windows.conf.json').bundle;
  assert.deepEqual(windows.targets, ['nsis']);
  assert.deepEqual(windows.windows, { webviewInstallMode: { type: 'downloadBootstrapper', silent: false } });
  assert.deepEqual(config.bundle.resources, resources);
  assert.equal(config.bundle.externalBin, undefined);
  assert.equal(config.identifier, 'dev.zonecode.desktop');
  assert.equal(config.bundle.macOS.minimumSystemVersion, '12.0');
  for (const icon of config.bundle.icon) {
    assert.ok(readFileSync(new URL(`../src-tauri/${icon}`, import.meta.url)).length > 0);
  }
});

const text = file => readFileSync(new URL(`../${file}`, import.meta.url), 'utf8');

test('packaged Playwright is the pinned runtime, not the test runner or a browser cache', () => {
  const core = 'node_modules/playwright-core';
  const manifest = json('package.json');
  const locked = json('package-lock.json').packages[core];
  assert.equal(manifest.dependencies['playwright-core'], '1.61.1');
  assert.equal(locked.version, manifest.dependencies['playwright-core']);
  assert(!locked.dev);
  const browser = json(`${core}/browsers.json`).browsers.find(b => b.name === 'chromium');
  assert.equal(browser.revision, '1228');
  assert.equal(browser.browserVersion, '149.0.7827.55');
  const files = resourceFiles();
  for (const name of ['index.js', 'lib/coreBundle.js', 'browsers.json', 'LICENSE', 'NOTICE', 'ThirdPartyNotices.txt']) {
    assert.equal(files[`../${core}/${name}`], `playwright-core/${name}`);
  }
  assert.equal(Object.keys(files).length, 3 + 106);
});

test('current version has dated notes and matches both dependency locks', () => {
  const { version, scripts } = json('package.json');
  assert.equal(checkVersion(), version);
  assert.match(scripts.build, /^npm run version:check && /);
  for (const file of ['package-lock.json', 'src-tauri/Cargo.toml', 'src-tauri/Cargo.lock', 'CHANGELOG.md']) {
    const changed = text(file).replaceAll(version, '999.999.999');
    assert.throws(() => checkVersion(name => name === file ? changed : text(name)), /mismatch|current version/);
  }
  for (const entry of [`## ${version} — no date\n- Change`, `## ${version} — 2026-12-22\n`, text('CHANGELOG.md').repeat(2)]) {
    assert.throws(() => checkVersion(name => name === 'CHANGELOG.md' ? entry : text(name)), /changelog/i);
  }
});

test('test-only packaging has explicit labels, notices, matching versions and no release step', () => {
  const { scripts, version, private: local } = json('package.json');
  assert.equal(local, true);
  assert.equal(json('package-lock.json').packages[''].version, version);
  assert.equal(text('src-tauri/Cargo.toml').match(/^version = "(.+)"$/m)?.[1], version);
  assert.match(text('src-tauri/Cargo.toml'), /^publish = false$/m);
  assert.equal(scripts['package:test'], 'npm run desktop:build && node scripts/audit-package.mjs');
  assert.equal(scripts['package:audit'], 'node scripts/audit-package.mjs');
  assert.match(text('scripts/build-test.mjs'), /'--no-sign', '--', '--locked'/);
  assert.match(text('scripts/audit-package.mjs'), /TEST-UNSIGNED/);
  assert.match(text('TEST_BUILD.txt'), /NOT SIGNED FOR DISTRIBUTION/);
  assert.match(text('src/i18n/releases.ts'), /No publisher signature/);
  const notices = text('THIRD_PARTY_NOTICES.txt');
  assert.match(notices, /Generated by scripts\/notices.py/);
  assert.ok(notices.includes(text('packages/chat-ui/legacy/LICENSE').trim()));
  const rust = text('rust-toolchain.toml').match(/^channel = "(.+)"$/m)[1];
  assert.ok(notices.includes(`Rust ${rust} standard library notices`));
  for (const [path, pkg] of Object.entries(json('package-lock.json').packages)) {
    if (!path) continue;
    const name = path.split('node_modules/').at(-1);
    assert.ok(notices.includes(`npm | ${name}@${pkg.version} | ${pkg.license} |`), name);
  }
  const ignored = text('.gitignore').split(/\r?\n/);
  for (const rule of ['/test-packages/', '/tests/.data/', '*.zcbackup', '*.log', '.env', '*.key', '*.pem', '*.pfx', '*.p12']) {
    assert(ignored.includes(rule), rule);
  }
});

test('macOS test signing accepts only an explicit local fingerprint or an unconfigured checkout', t => {
  const dir = mkdtempSync(join(tmpdir(), 'zonecode-signing-'));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const file = join(dir, '.zonecode-development.sha256');
  assert.equal(developmentPin(dir), null);
  assert.deepEqual(signingArgs(developmentPin(dir)), ['--sign', '-']);
  for (const invalid of ['', '-', 'ZoneCode Development', 'a'.repeat(40), 'Q'.repeat(64), 'a'.repeat(64) + '\nextra']) {
    writeFileSync(file, invalid);
    assert.throws(() => developmentPin(dir));
  }
  writeFileSync(file, 'AF'.repeat(32) + '\n');
  assert.equal(developmentPin(dir), 'af'.repeat(32));
  linkSync(file, join(dir, 'second'));
  assert.throws(() => developmentPin(dir));
  assert.ok(text('.gitignore').split(/\r?\n/).includes('/.zonecode-development.sha256'));
  assert.match(text('scripts/audit-package.mjs'), /TEST-SELF-SIGNED/);
});

test('archive inventory rejects extra files, directories, linked and missing content', t => {
  const dir = mkdtempSync(join(tmpdir(), 'zonecode-inventory-'));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const path = join(dir, 'TEST_BUILD.txt');
  const expected = ['TEST_BUILD.txt'];
  const audit = () => inventory(dir, expected);
  assert.throws(audit, /Incomplete/);
  writeFileSync(path, 'test');
  assert.deepEqual(audit(), [{ path: expected[0], bytes: 4, sha256: hash('test') }]);
  writeFileSync(join(dir, 'chat.log'), 'synthetic');
  assert.throws(audit, /Unexpected package file/);
  rmSync(join(dir, 'chat.log'));
  mkdirSync(join(dir, 'sessions'));
  assert.throws(audit, /Unexpected package directory/);
  rmSync(join(dir, 'sessions'), { recursive: true });
  linkSync(path, join(dir, 'linked'));
  assert.throws(audit, /Unexpected package file/);
});

test('privacy scan catches fixture, path and key markers without printing the matched content', () => {
  for (const sample of ['ZONECODE_PROBE_MISSING_CLI', 'tests/.data/chat', '-----BEGIN PRIVATE KEY-----']) {
    for (const encoding of ['utf8', 'utf16le']) assert.throws(() => inspectBytes(Buffer.from(sample, encoding)), /Disallowed local or test marker/);
  }
  assert.throws(() => inspectBytes(Buffer.from('/Users/synthetic/.cargo/registry')), /Personal build path/);
  assert.throws(() => inspectBytes(Buffer.from(JSON.stringify({ apiKey: 'synthetic-test-value' }))), /Potential credential/);
  assert.doesNotThrow(() => inspectBytes(Buffer.from('/cargo-home/registry')));
});

test('the initial local shell has only the two version permissions', () => {
  const { app } = json('src-tauri/tauri.conf.json');
  const capability = json('src-tauri/capabilities/main.json');
  assert.deepEqual(app.security.capabilities, [capability.identifier]);
  assert.deepEqual(capability.webviews, [app.windows[0].label]);
  assert.equal(capability.remote, undefined);
  assert.deepEqual(capability.permissions, ['core:app:allow-version', 'core:app:allow-tauri-version']);
});

test('npm dependencies are pinned and resolved without sibling packages', () => {
  const manifest = json('package.json');
  const lock = json('package-lock.json');
  for (const [name, version] of Object.entries({ ...manifest.dependencies, ...manifest.devDependencies })) {
    assert.match(version, /^\d+\.\d+\.\d+$/);
    assert.equal(lock.packages[`node_modules/${name}`].version, version);
  }
  for (const pkg of Object.values(lock.packages)) {
    if (pkg.resolved) assert.match(pkg.resolved, /^https:\/\//);
  }
});
