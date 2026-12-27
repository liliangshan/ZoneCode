// Shared by the package audit and fixture tests. Never print a matched string or user path.
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { lstatSync, readdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { homedir } from 'node:os';
import { checkVersion } from './check-version.mjs';
import { developmentPin } from './mac-signing.mjs';
import { chatAssets, renderChatPage } from '../packages/chat-ui/assets.js';

export const resources = {
  '../LICENSE': 'LICENSE.txt',
  '../THIRD_PARTY_NOTICES.txt': 'THIRD_PARTY_NOTICES.txt',
  '../TEST_BUILD.txt': 'TEST_BUILD.txt',
  '../node_modules/playwright-core': 'playwright-core',
};
export const hash = bytes => createHash('sha256').update(bytes).digest('hex');
export const fileHash = path => hash(readFileSync(path));
export const json = path => JSON.parse(readFileSync(path, 'utf8'));

// Tauri preserves this directory hierarchy. Pin the exact npm contents, not everything
// that happens to be in node_modules at packaging time (including local browser caches).
export function resourceFiles() {
  const files = {};
  for (const [source, target] of Object.entries(resources)) {
    if (target !== 'playwright-core') { files[source] = target; continue; }
    const root = source.slice(3);
    const digest = createHash('sha256');
    const paths = [];
    function visit(relative) {
      assert(lstatSync(join(root, relative)).isDirectory(), 'Invalid Core resource root');
      for (const entry of readdirSync(join(root, relative), {withFileTypes:true})) {
        const name = relative + entry.name;
        if (entry.isDirectory()) visit(name + '/');
        else {
          assert(entry.isFile(), 'Unexpected Core resource link');
          paths.push(name);
        }
      }
    }
    visit('');
    for (const name of paths.sort()) {
      files[`${source}/${name}`] = `${target}/${name}`;
      digest.update(name + '\0').update(Buffer.from(fileHash(join(root, name)), 'hex'));
    }
    assert.equal(digest.digest('hex'), '8bec8f1835f506c632c4b5f06fefb066ada6b24b181b09633ca2c8549efb04f3',
      'Bundled playwright-core differs from the reviewed 1.61.1 package');
  }
  return files;
}

// Only the inputs to the test build. Do not traverse target, dist, .git or the user's environment.
export function buildInputs() {
  checkVersion();
  const paths = ['package.json', 'package-lock.json', 'CHANGELOG.md', 'scripts/check-version.mjs',
    'index.html', 'tsconfig.json', 'vite.config.ts',
    'rust-toolchain.toml', 'scripts/build-test.mjs', 'scripts/package-policy.mjs', 'scripts/mac-signing.mjs',
    'src-tauri/Cargo.toml', 'src-tauri/Cargo.lock', 'src-tauri/build.rs', 'src-tauri/tauri.conf.json',
    'src-tauri/tauri.macos.conf.json', 'src-tauri/tauri.windows.conf.json', 'src-tauri/Info.plist',
    ...Object.keys(resourceFiles()).map(name => name.slice(3))];
  function add(folder) {
    assert(lstatSync(folder).isDirectory(), 'Unexpected source link');
    for (const entry of readdirSync(folder, { withFileTypes: true })) {
      const path = `${folder}/${entry.name}`;
      if (entry.isDirectory()) add(path);
      else {
        assert(entry.isFile(), 'Unexpected source link');
        paths.push(path);
      }
    }
  }
  for (const folder of ['src', 'packages', 'src-tauri/src', 'src-tauri/capabilities', 'src-tauri/icons']) add(folder);
  return hash(JSON.stringify(paths.sort().map(path => [path, fileHash(path)])));
}

export const release = 'src-tauri/target/release';
export const receipt = `${release}/zonecode-test-build.json`;
export const macApp = `${release}/bundle/macos/ZoneCode.app`;
export const windowsInstaller = `${release}/bundle/nsis/ZoneCode_${json(new URL('../package.json', import.meta.url)).version}_${process.arch}-setup.exe`;

// Bind a later audit to the actual build, not an unrelated app or a rebuilt dist directory.
export function buildRecord() {
  const mac = process.platform === 'darwin';
  return {
    platform: process.platform, arch: process.arch, node: process.version,
    inputs: buildInputs(), frontend: hash(JSON.stringify(checkFrontend())),
    executable: fileHash(mac ? `${macApp}/Contents/MacOS/zonecode` : `${release}/zonecode.exe`),
    ...(mac ? { developmentCertificate: developmentPin(process.cwd()) } : { installer: fileHash(windowsInstaller) }),
  };
}

/** Reject extra directories too: a test bundle has a small, closed file set. */
export function inventory(root, expected) {
  const files = [];
  function visit(prefix) {
    const folder = join(root, prefix);
    assert(lstatSync(folder).isDirectory(), 'Expected a directory, not a link');
    for (const name of readdirSync(folder).sort()) {
      const item = prefix + name;
      const meta = lstatSync(join(root, item));
      if (meta.isDirectory()) {
        assert(expected.some(s => s.startsWith(item + '/')), 'Unexpected package directory');
        visit(item + '/');
      } else {
        assert(meta.isFile() && meta.nlink === 1 && expected.includes(item), 'Unexpected package file or link');
        assert(meta.size > 0, `Empty package file: ${item}`);
        const data = readFileSync(join(root, item));
        inspectBytes(data, item);
        files.push({ path: item, bytes: meta.size, sha256: hash(data) });
      }
    }
  }
  visit('');
  assert.deepEqual(files.map(f => f.path).sort(), [...expected].sort(), 'Incomplete package inventory');
  return files;
}

/** A bounded check for accidental build paths, test content or plaintext key material, not a guarantee. */
export function inspectBytes(bytes, label = 'payload') {
  const samples = new Set([homedir(), process.cwd(), 'Window ownership check', 'zonecode-lifecycle-',
    'dev.zonecode.chatprobe', 'dev.zonecode.previewprobe', 'dev.zonecode.lifecycleprobe',
    'ZONECODE_PROBE_MISSING_CLI', 'ZC_SITE PASS', 'private-selection /Users/fixture',
    'tests/.data/', 'tests\\.data\\', '-----BEGIN PRIVATE KEY-----', '-----BEGIN RSA PRIVATE KEY-----']);
  for (const sample of samples) {
    if (sample.length < 4) continue;
    for (const value of new Set([sample, sample.replaceAll('\\', '/')])) {
      assert(!bytes.includes(Buffer.from(value)) && !bytes.includes(Buffer.from(value, 'utf16le')), `Disallowed local or test marker in ${label}`);
    }
  }
  const visible = bytes.toString('latin1');
  assert(!/(?:\/Users\/|[A-Za-z]:[\\/]Users[\\/])[^\s/\\\x00]{1,80}[\\/](?:\.cargo|\.rustup|Desktop|Documents|AppData|wwwroot)[\\/]/i.test(visible), `Personal build path in ${label}`);
  assert(!/(?:["'](?:apiKey|api_key|password|accessToken|refreshToken)["']\s*:\s*["'][^"'\s]{10,}["']|\b(?:ghp_|npm_|sk-ant-)[A-Za-z0-9_-]{30,})/.test(visible), `Potential credential in ${label}`);
}

export function checkFrontend() {
  const names = readdirSync('dist/assets');
  for (const ext of ['js','css']) assert.equal(names.filter(n => new RegExp(`^index-[A-Za-z0-9_-]+\\.${ext}$`).test(n)).length, 1);
  assert.equal(names.length, 2, 'Unexpected web assets');
  const files = inventory('dist', ['index.html', ...names.map(n => `assets/${n}`), 'chat/index.html', ...chatAssets.map(n => `chat/${n}`)]);
  const html = readFileSync('dist/index.html','utf8');
  for (const name of names) assert(html.includes(`/assets/${name}`));
  for (const name of [...chatAssets, 'index.html']) {
    const source = readFileSync(join('packages/chat-ui/legacy', name), 'utf8');
    assert.equal(fileHash(join('dist/chat', name)), hash(name === 'index.html' ? renderChatPage(source) : source), `Unexpected chat content: ${name}`);
  }
  const js = readFileSync(join('dist/assets', names.find(n => n.endsWith('.js'))),'utf8');
  assert(js.includes('No publisher signature'), 'Test build warning is absent');
  return files;
}
