// Common inputs and parsers. Importing this module never runs the release checks.
import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { stripVTControlCharacters } from 'node:util';

export const root = fileURLToPath(new URL('../', import.meta.url));
export const frontend = { typecheck: 'npm run typecheck', unit: 'npm test', build: 'npm run build' };
export const browser = 'npm run test:e2e -- --workers=3';

// Same defaults as check. Verify opts into locked offline formatting, lifecycle lint and serial tests.
export function native(offline = false) {
  const lock = offline ? '--locked --offline' : '--locked';
  return {
    format: offline ? `cargo ${lock} fmt --check` : 'cargo fmt --check',
    lint: `cargo clippy ${lock} --all-targets -- -D warnings`,
    test: `cargo test ${lock} -- --test-threads=${offline ? 1 : 2}`,
  };
}

export function locks() {
  const hashes = {};
  for (const file of ['package-lock.json', 'src-tauri/Cargo.lock']) {
    hashes[file] = createHash('sha256').update(readFileSync(join(root, file))).digest('hex');
  }
  return hashes;
}

// Fixed commands only. npm runs through its JS entry point on Windows too.
export function capture(command, env, extra = []) {
  const [tool, ...args] = command.split(' ');
  if (tool === 'npm') args.unshift(process.env.npm_execpath);
  return spawnSync(tool === 'npm' || tool === 'node' ? process.execPath : tool, [...args, ...extra], {
    cwd: tool === 'cargo' ? join(root, 'src-tauri') : root, env, encoding: 'utf8',
    windowsHide: true, maxBuffer: 32 * 1024 * 1024,
  });
}

export function clean(output) {
  return stripVTControlCharacters(output ?? '').replaceAll('\r', '');
}

/** Parse either Node's TAP or spec summary. A missing count is not a zero-test success. */
export function nodeCounts(output) {
  const result = {};
  for (const [, key, value] of output.matchAll(/^(?:#|ℹ)\s+(pass|fail|skipped|cancelled|todo)\s+(\d+)\s*$/gm)) {
    result[key] = Number(value);
  }
  if (['pass', 'fail', 'skipped', 'cancelled', 'todo'].some(key => result[key] === undefined)) return null;
  return { passed: result.pass, failed: result.fail + result.cancelled, skipped: result.skipped + result.todo };
}

/** Sum Cargo's individual harnesses. Filtered tests are not skips. */
export function rustCounts(output, onHarness) {
  const rows = [...output.matchAll(/^test result: (?:ok|FAILED)\. (\d+) passed; (\d+) failed; (\d+) ignored;/gm)];
  if (!rows.length) return null;
  const counts = { passed: 0, failed: 0, skipped: 0 };
  let start = 0;
  for (const row of rows) {
    const [, passed, failed, ignored] = row.map(Number);
    counts.passed += passed;
    counts.failed += failed;
    counts.skipped += ignored;
    onHarness?.({ passed, failed, ignored }, output.slice(start, row.index));
    start = row.index + row[0].length;
  }
  return counts;
}

export function visitBrowser({ suites }, visit) {
  function walk(suite) {
    for (const spec of suite.specs ?? []) for (const test of spec.tests) visit(spec, test);
    for (const child of suite.suites ?? []) walk(child);
  }
  for (const suite of suites) walk(suite);
}

/** Each test/project pair counts once, regardless of how many attempts it took. */
export function browserReport(report, onTest) {
  const { stats } = report;
  const projects = {};
  visitBrowser(report, (spec, test) => {
    const name = test.projectName;
    if (onTest && name !== 'chromium' && name !== 'webkit') throw new Error('unexpected engine');
    const project = projects[name] ??= { expected: 0, unexpected: 0, skipped: 0, flaky: 0 };
    project[test.status]++;
    onTest?.(spec, test, project);
  });
  if (!projects.chromium || !projects.webkit) return null;
  return { passed: stats.expected, failed: stats.unexpected, skipped: stats.skipped, flaky: stats.flaky, projects };
}
