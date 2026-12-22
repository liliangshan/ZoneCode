// Offline preflight. Building the same source twice must never change its version.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const read = file => readFileSync(new URL(`../${file}`, import.meta.url), 'utf8');

export function checkVersion(load = read) {
  const { version } = JSON.parse(load('package.json'));
  assert.match(version, /^(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)$/, 'Expected major.minor.patch');
  const lock = JSON.parse(load('package-lock.json'));
  assert.equal(lock.version, version, 'package-lock.json version mismatch');
  assert.equal(lock.packages[''].version, version, 'npm root package version mismatch');
  for (const file of ['src-tauri/Cargo.toml', 'src-tauri/Cargo.lock']) {
    const native = load(file).match(/^name = "zonecode"\r?\nversion = "([^"]+)"$/m)?.[1];
    assert.equal(native, version, `${file}: zonecode version mismatch`);
  }
  for (const file of ['tauri.conf.json', 'tauri.macos.conf.json', 'tauri.windows.conf.json']) {
    const config = JSON.parse(load(`src-tauri/${file}`));
    assert.equal(config.version, undefined, `${file}: inherit the application version from Cargo`);
  }
  const entries = load('CHANGELOG.md').split(/^## /m).slice(1);
  const latest = entries[0] ?? '';
  assert.ok(latest.startsWith(`${version} — `), 'CHANGELOG.md must start with the current version');
  assert.match(latest.split('\n')[0], / — \d{4}-\d{2}-\d{2}\b/, 'Date the latest changelog entry');
  assert.match(latest, /^- \S/m, 'Describe at least one change in the latest changelog entry');
  assert.ok(!entries.slice(1).some(entry => entry.startsWith(`${version} — `)), 'Duplicate changelog version');
  return version;
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  console.log(`ZoneCode ${checkVersion()}: manifests, lockfiles and changelog agree.`);
}
