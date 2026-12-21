// Run the repository checks in release order. Editor diagnostics are a separate prerequisite:
// a command-line process cannot inspect the user's VS Code Problems panel.
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { release } from 'node:os';
import { join, relative } from 'node:path';
import { browser, browserReport, capture, clean, frontend, locks, native, nodeCounts, root, rustCounts } from './check-core.mjs';

const npm = process.env.npm_execpath;
const options = new Set(process.argv.slice(2));
if (!npm || [...options].some(option => !['--cli', '--native-chat', '--controller'].includes(option))) {
  throw new Error('Usage: npm run check -- [--cli] [--native-chat] [--controller]');
}
const platform = `${process.platform}-${process.arch}`;
const parent = join(root, 'tests', '.data');
mkdirSync(parent, { recursive: true });
const dir = mkdtempSync(join(parent, `check-${platform}-`));
const summary = join(dir, 'summary.json');
const browserFile = join(dir, 'playwright.json');
const report = {
  platform, osRelease: release(), node: process.version, started: new Date().toISOString(),
  editorDiagnostics: 'separate', steps: [], complete: false,
};

/** Read this run's own machine-readable Playwright report, then discard its detailed page data. */
function browserCounts() {
  try {
    return browserReport(JSON.parse(readFileSync(browserFile, 'utf8')));
  } finally {
    rmSync(browserFile, { force: true });
  }
}

/** Count only top-level Go suites. The stricter ownership gate can fail even if its fixture passed. */
function goCounts(output) {
  const passed = (output.match(/^--- PASS: TestZoneCode/gm) ?? []).length;
  const failed = (output.match(/^--- FAIL: TestZoneCode/gm) ?? []).length;
  const skipped = (output.match(/^--- SKIP: TestZoneCode/gm) ?? []).length;
  return passed + failed + skipped ? { passed, failed, skipped } : null;
}

/** Treat each standalone driver as one scenario, not one test per click or per screenshot. */
function scenario(marker) {
  return output => marker.test(output) ? { passed: 1, failed: 0, skipped: 0 } : null;
}

/** Persist each command independently. An interrupted run must not look like a complete run. */
function save() {
  writeFileSync(summary, `${JSON.stringify(report, null, 2)}\n`, { mode: 0o600 });
}

/** Run fixed arguments without a shell. Use npm's own JS entry point on Windows and macOS.
 * Continue after failures so an unrelated build or probe can still produce separate evidence. */
function check(group, command, counts, option) {
  const step = { group, command, cwd: command.startsWith('cargo ') ? 'src-tauri' : '.', exitCode: null, tests: null };
  report.steps.push(step);
  if (option && !options.has(option)) {
    step.status = 'not-run';
    step.reason = `requires ${option}`;
    save();
    return;
  }
  console.log(`\n[${group}] ${command}`);
  const env = { ...process.env, NO_COLOR: '1', CARGO_TERM_COLOR: 'never' };
  delete env.FORCE_COLOR;
  if (counts === browserCounts) env.PLAYWRIGHT_JSON_OUTPUT_FILE = browserFile;
  const start = Date.now();
  const result = capture(command, env);
  step.durationMs = Date.now() - start;
  step.exitCode = result.status;
  if (result.signal) step.signal = result.signal;
  if (result.error) step.error = result.error.code ?? 'spawn-error';
  const output = clean(`${result.stdout ?? ''}\n${result.stderr ?? ''}`);
  if (counts) {
    try { step.tests = counts(output); } catch { step.error = 'missing-or-invalid-test-report'; }
    if (!step.tests && result.status === 0) step.error = 'missing-test-counts';
  }
  if (command.endsWith('--require-persistent') && output.includes('GAP:')) step.error = 'ownership-not-persistent';
  if (output.includes('Some chunks are larger')) step.warning = 'vite-chunk-size';
  const ok = step.exitCode === 0 && !step.error && (!counts ||
    (step.tests?.passed > 0 && step.tests.failed === 0 && !step.tests.flaky));
  step.status = ok ? 'passed' : 'failed';
  save();
  if (!ok) {
    process.exitCode = 1;
    console.error(output.trim());
  }
  console.log(JSON.stringify(step));
}

report.locks = locks();
console.log(`Local verification: ${relative(root, summary)}`);
save();
const rust = native();
check('frontend', frontend.typecheck);
check('frontend', frontend.unit, nodeCounts);
check('frontend', frontend.build);
check('rust', rust.format);
check('rust', rust.lint);
check('rust', rust.test, rustCounts);
check('browser', `${browser} --reporter=list,json`, browserCounts);
check('cli', 'npm run test:dual-cli', nodeCounts, '--cli');
check('cli', 'npm run test:demo', scenario(/^PASS: two authorized edits,/m), '--cli');
check('native-probe', 'npm run test:chat-native', scenario(/^ZC_CHAT .*"passed":true/m), '--native-chat');
for (const suite of ['office', 'reconnect', 'cross', 'queue-photos', 'queue-reports']) {
  check('controller', `npm run test:${suite}`, goCounts, '--controller');
}
check('controller-gate', 'npm run test:remote-owner -- --require-persistent', goCounts, '--controller');
check('package', 'npm run desktop:build');
report.locksUnchanged = JSON.stringify(report.locks) === JSON.stringify(locks());
if (!report.locksUnchanged) process.exitCode = 1;
report.complete = true;
report.exitCode = process.exitCode ?? 0;
report.finished = new Date().toISOString();
save();
console.log(`\nExit ${report.exitCode}: ${relative(root, summary)} (package creation is not desktop interaction verification)`);
