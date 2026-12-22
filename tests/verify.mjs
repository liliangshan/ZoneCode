// Non-packaging gates only. Never load check.mjs or forward user arguments to a child process.
import assert from 'node:assert/strict';
import { existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { release } from 'node:os';
import { join, relative, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { checkFrontend } from '../scripts/package-policy.mjs';
import { browser, browserReport, capture, clean, frontend, locks, native, nodeCounts, root, rustCounts } from './check-core.mjs';
import { browserList, candidates, engines, focus, ignoredTests, rustList, specs, verifyDocs } from './verify-inventory.mjs';

const cargoTest = 'cargo test --locked --offline';
const e2e = 'npm run test:e2e --';
const reporter = '--forbid-only --reporter=json';
const rust = native(true);
const step = (gate, id, command, kind) => ({ gate, id, command, kind });

// One plan drives both modes. No release, native probe, installed CLI, network or controller options.
export function steps() {
  return [
    step(1, 'preflight'),
    step(1, 'rust-list', `${cargoTest} -- --list`),
    step(1, 'browser-list', 'node node_modules/@playwright/test/cli.js test --list --forbid-only --reporter=json'),
    ...['z24', 'z25', 'z26'].map(id => step(1, id, `${cargoTest} --lib ${id}_ -- --test-threads=1`, 'rust')),
    step(1, 'z27', 'node --test tests/verify.test.mjs', 'node'),
    step(1, 'browser-z26', `${e2e} --grep=Z26 --workers=2 ${reporter}`, 'browser'),
    step(2, 'typecheck', frontend.typecheck),
    step(2, 'typecheck-chat', 'npm run typecheck:chat'),
    step(2, 'unit', frontend.unit, 'node'),
    step(2, 'protocol', 'npm run test:protocol', 'protocol'),
    step(2, 'web-build', frontend.build),
    step(3, 'rustfmt', rust.format),
    step(3, 'clippy', rust.lint),
    step(3, 'clippy-lifecycle', rust.lint.replace(' -- -D', ' --features lifecycle-probe -- -D')),
    step(4, 'native', rust.test, 'full-rust'),
    step(5, 'browser-focus', `${e2e} ${focus.join(' ')} --workers=2 ${reporter}`, 'browser'),
    step(5, 'browser-full', `${browser} ${reporter}`, 'browser'),
    step(6, 'notices', 'python3 -I scripts/notices.py --check'),
    step(6, 'web-resources'),
    step(6, 'links-and-privacy'),
  ];
}

function plan() {
  return {
    platform: `${process.platform}-${process.arch}`, osRelease: release(), node: process.version,
    editorDiagnostics: 'separate', started: new Date().toISOString(), locks: locks(), complete: false,
    browserFiles: specs().length, focusFiles: focus.length,
    steps: steps().map(({ gate, id }) => ({ gate, id, status: 'not-run' })),
  };
}

const lengths = groups => Object.fromEntries(Object.entries(groups).map(([key, values]) => [key, values.length]));
const equalNames = (a, b) => a.length === b.length && new Set(a).size === a.length && a.every(n => b.includes(n));

function rustTests(output, descriptor, inventory) {
  const full = descriptor.kind === 'full-rust';
  const targets = ['library', 'application', 'docs'];
  const rows = [];
  const failures = [];
  const counts = rustCounts(output, (totals, body) => {
    const names = [...body.matchAll(/^test (.+?) \.\.\. (ok|FAILED|ignored)(?:, .*?)?$/gm)];
    // Cargo can stop after the first failing harness. Keep only 1-based positions
    // in that harness's --list output, never case text, assertion details or paths.
    if (full && totals.failed) {
      const harness = targets[rows.length];
      const listed = inventory.rust?.[harness] ?? [];
      const failed = names.filter(m => m[2] === 'FAILED').map(m => m[1]);
      if (failed.length === totals.failed && new Set(failed).size === failed.length && failed.every(n => listed.includes(n))) {
        for (const name of failed) failures.push({ harness, ordinal: listed.indexOf(name) + 1 });
      }
    }
    rows.push({ totals, names: names.map(m => m[1]), ignored: names.filter(m => m[2] === 'ignored').map(m => m[1]) });
  });
  if (failures.length && failures.length === counts?.failed) counts.failures = failures;
  if (!counts || counts.passed === 0 || counts.failed) return counts;
  if (!full) {
    if (rows.length !== 1) return null;
    if (/^z\d+$/.test(descriptor.id)) {
      const expected = inventory.rust.library.filter(n => n.includes(`${descriptor.id}_`));
      if (!equalNames(rows[0].names, expected) || counts.passed !== expected.length) return null;
    }
    return counts;
  }
  if (rows.length !== targets.length) return null;
  const harnesses = {};
  for (const [index, name] of targets.entries()) {
    const { totals, names, ignored } = rows[index];
    if (!equalNames(names, inventory.rust[name]) || totals.passed + totals.ignored !== names.length ||
        totals.ignored !== ignored.length || (!totals.passed && name !== 'docs')) return null;
    harnesses[name] = totals;
  }
  if (!equalNames(rows.flatMap(r => r.ignored), Object.values(inventory.ignored).flat())) return null;
  const { skipped: ignored, ...executed } = counts;
  return { ...executed, ignored, harnesses, ignoredGroups: lengths(inventory.ignored) };
}

// npm/Vite can precede the single JSON report. Keep it in memory, never in summary or a raw file.
function playwright(output) {
  const offset = output.search(/^\{\s*"config"\s*:/m);
  assert(offset !== -1);
  return JSON.parse(output.slice(offset));
}

function browserTests(output, ids) {
  const data = playwright(output);
  const seen = { chromium: [], webkit: [] };
  // Only the allowlisted layout coordinates below may accompany the first failure.
  const failures = [];
  const tests = browserReport(data, ({ id, file, line, title }, test, project) => {
    assert(['expected', 'unexpected', 'skipped', 'flaky'].includes(test.status));
    const first = test.results[0]?.status;
    if (first !== 'passed' && /^[\w-]+\.spec\.(ts|mjs)$/.test(file) && Number.isSafeInteger(line) && line > 0) {
      const status = ['failed', 'timedOut', 'interrupted', 'skipped'].includes(first) ? first : 'unknown';
      const failure = { engine: test.projectName, file, line, status };
      const layout = layoutFailure(file, title, test.results[0]);
      if (layout) failure.layout = layout;
      failures.push(failure);
    }
    project.firstPassed = (project.firstPassed ?? 0) + Number(first === 'passed');
    project.firstFailed = (project.firstFailed ?? 0) + Number(['failed', 'timedOut', 'interrupted'].includes(first));
    project.retries = (project.retries ?? 0) + Math.max(0, test.results.length - 1);
    seen[test.projectName].push(id);
  });
  if (!tests) return { reason: 'missing-engine' };
  if (failures.length) tests.failures = failures;
  for (const key of ['expected', 'unexpected', 'skipped', 'flaky']) {
    assert.equal(data.stats[key], engines.reduce((n, engine) => n + tests.projects[engine][key], 0));
  }
  for (const engine of engines) {
    const project = tests.projects[engine];
    if (!equalNames(seen[engine], ids[engine])) return { tests, reason: 'selection-mismatch' };
    if (project.firstPassed !== project.expected || project.retries || !project.firstPassed) {
      return { tests, reason: tests.flaky ? 'flaky' : tests.failed ? 'test-failed' : 'incomplete-engine' };
    }
  }
  return { tests, reason: data.errors.length ? 'browser-error' : undefined };
}

// The reporter shares a declaration line across seven languages. Never copy a
// title, annotation, path, assertion message, attachment or call log verbatim.
function layoutFailure(file, title, attempt) {
  const match = /^(Z68|Z70) (desktop|non-queue) (tick|examples) layout (zh-cn|zh-tw|en|ja|ko|fr|de)$/.exec(title);
  if (!match || file !== (match[2] === 'desktop' ? 'chat-content.spec.ts' : 'chat-adapter.spec.mjs')) return;
  const result = { language: match[4] };
  const label = Array.isArray(attempt?.annotations) && attempt.annotations.find(a => a?.type === 'chat-layout')?.description;
  const cell = typeof label === 'string' && /^(setup|history|language|expand|input|resize|theme|width|reflow|focus|hover|focused|underline|style|count|compare|accessible|geometry|destination|screenshot|collapse|selection|draft|actions|isolation)(?::(320|760):(light|dark)(?::(user|body|tool)(?::(reference|target|long))?)?)?$/.exec(label);
  if (cell) {
    result.stage = cell[1];
    if (cell[2]) Object.assign(result, { width: Number(cell[2]), theme: cell[3] });
    if (cell[4]) result.region = cell[4];
    if (cell[5]) result.link = cell[5];
  }
  const sources = [file, 'tickLinks.ts', 'tickExamples.ts', 'executionDesktop.ts'];
  for (const location of [attempt?.error?.location, attempt?.errorLocation]) {
    if (!Number.isSafeInteger(location?.line) || location.line <= 0) continue;
    const source = sources.find(name => location.file === join(root, 'tests/browser', name) || location.file === name);
    if (source) {
      Object.assign(result, { source, sourceLine: location.line });
      break;
    }
  }
  return result;
}

export function evaluate(descriptor, result, inventory) {
  const { gate, id, kind } = descriptor;
  const entry = { gate, id, status: 'failed', exitCode: result.status };
  const output = clean(result.stdout);
  if (result.error || result.signal || result.status !== 0) entry.reason = result.error?.code === 'ENOENT' ? 'missing-tool' : 'command-failed';
  if (clean(result.stderr).includes('Some chunks are larger') || output.includes('Some chunks are larger')) entry.warning = 'vite-chunk-size';
  try {
    let counts;
    if (kind === 'browser') {
      const { tests, reason } = browserTests(output, inventory[id] ?? inventory.browser);
      counts = tests;
      if (reason) entry.reason = reason;
    } else if (kind === 'node') counts = nodeCounts(output);
    else if (kind === 'rust' || kind === 'full-rust') counts = rustTests(output, descriptor, inventory);
    else if (kind === 'protocol') {
      const node = nodeCounts(output);
      const native = rustCounts(output);
      if (node && native) {
        counts = { node, native, passed: node.passed + native.passed, failed: node.failed + native.failed,
          skipped: node.skipped + native.skipped };
        if (!node.passed || !native.passed) entry.reason ??= 'zero-match';
      }
    }
    if (counts) {
      entry.tests = counts;
      if (counts.failed) entry.reason ??= 'test-failed';
      else if (counts.skipped) entry.reason ??= 'skipped';
      else if (counts.flaky) entry.reason ??= 'flaky';
      else if (!counts.passed) entry.reason ??= 'zero-match';
    } else if (kind) entry.reason ??= 'missing-or-invalid-counts';
  } catch { entry.reason ??= 'invalid-report'; }
  if (!entry.reason) entry.status = 'passed';
  return entry;
}

export function finish(report, current) {
  report.locksUnchanged = JSON.stringify(report.locks) === JSON.stringify(current);
  report.complete = report.steps.every(s => s.status !== 'not-run');
  report.exitCode = report.locksUnchanged && report.steps.length && report.steps.every(s => s.status === 'passed') ? 0 : 1;
  report.finished = new Date().toISOString();
  return report;
}

function environment(dir) {
  const env = {};
  // Keep local toolchain/cache discovery, not real CLI, model, proxy, signing or controller settings.
  const keep = /^(?:PATH|HOME|USERPROFILE|APPDATA|LOCALAPPDATA|SYSTEMROOT|WINDIR|COMSPEC|PATHEXT|LANG|LC_ALL|SHELL|USER|USERNAME|CARGO_HOME|RUSTUP_HOME|DEVELOPER_DIR|SDKROOT|LIB|LIBPATH|INCLUDE|VCINSTALLDIR|VCTOOLSINSTALLDIR|WINDOWSSDKDIR|PLAYWRIGHT_BROWSERS_PATH)$/i;
  for (const [key, value] of Object.entries(process.env)) if (keep.test(key)) env[key] = value;
  return { ...env, TMP: dir, TEMP: dir, TMPDIR: dir, NO_COLOR: '1', CARGO_TERM_COLOR: 'never',
    CARGO_NET_OFFLINE: 'true', RUSTUP_AUTO_INSTALL: '0', PLAYWRIGHT_SKIP_BROWSER_DOWNLOAD: '1',
    npm_config_offline: 'true', npm_config_ignore_scripts: 'true', npm_config_logs_max: '0', npm_config_update_notifier: 'false' };
}

function discover(descriptor, result, inventory) {
  if (descriptor.id === 'rust-list') {
    inventory.rust = rustList(clean(result.stdout));
    inventory.ignored = ignoredTests(inventory.paths, inventory.rust.library);
    return { listed: lengths(inventory.rust), ignored: lengths(inventory.ignored) };
  }
  if (descriptor.id === 'browser-list') {
    const suites = browserList(playwright(clean(result.stdout)));
    Object.assign(inventory, suites);
    return Object.fromEntries(Object.entries(suites).map(([key, ids]) => [key, lengths(ids)]));
  }
}

async function execute() {
  const report = plan();
  const parent = join(root, 'tests', '.data', 'project-evaluation');
  mkdirSync(parent, { recursive: true });
  const dir = mkdtempSync(join(parent, 'verify-'));
  const env = environment(dir);
  const inventory = {};
  const save = () => writeFileSync(join(dir, 'summary.json'), JSON.stringify(report, null, 2) + '\n', { mode: 0o600 });
  console.log(`Local summary: ${relative(root, dir)}/summary.json`);
  save();
  for (const [index, descriptor] of steps().entries()) {
    const { id, command, kind } = descriptor;
    const start = Date.now();
    const entry = report.steps[index];
    try {
      if (id === 'preflight') {
        const list = candidates();
        inventory.paths = list.paths;
        entry.candidates = list.counts;
        writeFileSync(join(dir, 'candidates.json'), JSON.stringify(list, null, 2) + '\n', { mode: 0o600 });
        const pw = await import('@playwright/test');
        if (engines.some(name => !existsSync(pw[name].executablePath()))) entry.reason = 'missing-engine';
        else if (!process.env.npm_execpath) entry.reason = 'requires-npm';
      } else if (id === 'web-resources') entry.resources = checkFrontend().length;
      else if (id === 'links-and-privacy') entry.checked = verifyDocs(inventory.paths);
      else {
        const out = join(dir, id);
        try {
          const result = capture(command, env, kind === 'browser' ? [`--output=${out}`] : []);
          Object.assign(entry, evaluate(descriptor, result, inventory));
          if (entry.status === 'passed' && id.endsWith('-list')) entry.inventory = discover(descriptor, result, inventory);
        } finally {
          // Only this invocation's disposable Playwright output (including failure context), not user files.
          if (kind === 'browser') rmSync(out, { recursive: true, force: true });
        }
      }
    } catch { entry.reason = 'invalid-or-missing-prerequisite'; }
    entry.status = entry.reason ? 'failed' : 'passed';
    entry.durationMs = Date.now() - start;
    save();
    console.log(JSON.stringify(entry));
    if (entry.status !== 'passed') break;
  }
  let current;
  try { current = locks(); } catch { current = null; }
  finish(report, current);
  save();
  console.log(JSON.stringify({ complete: report.complete, locksUnchanged: report.locksUnchanged, exitCode: report.exitCode }));
  return report.exitCode;
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const args = process.argv.slice(2);
  // npm may consume flags before the script sees argv. Do not treat those options as opt-ins either.
  if (args.length > 1 || args.length === 1 && args[0] !== '--plan' ||
      Object.keys(process.env).some(k => /^npm_config_(?:cli|controller|native_chat|package|desktop_build|ignored|plan)$/i.test(k))) {
    console.error('Invalid verification options.');
    process.exitCode = 2;
  } else {
    try {
      if (args.length) console.log(JSON.stringify(plan()));
      else process.exitCode = await execute();
    } catch {
      console.error('Verification prerequisites unavailable.');
      process.exitCode = 1;
    }
  }
}
