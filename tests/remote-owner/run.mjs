// Optional loopback integration only. Importing this runner does not start a process.
import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { lstat, mkdtemp, readFile, realpath, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const here = fileURLToPath(new URL('.', import.meta.url));
const root = resolve(here, '../..');
const pkg = 'lls.dev/remote-workspace/internal/control';
const owner = 'TestZoneCodeDirectoryOwnership';
const hubCases = {
  routes: 'TestZoneCodeHubRoutes', remount: 'TestZoneCodeSameSocketRemount',
  backlog: 'TestZoneCodeBacklog', grouping: 'TestZoneCodeDeviceGrouping',
};
const online = { passed: { main: 1, parallel: 1, blocked: 8, wrongRecipient: 0 } };
const evidence = {
  ownership: {
    [`${owner}/extension-first`]: online,
    [`${owner}/zonecode-first`]: online,
    [`${owner}/simultaneous`]: online,
    [`${owner}/reconnect`]: online,
    // Two verified products. Before they existed, the competitor was admitted here and the owner was refused.
    [`${owner}/reconnect/competitor-first`]: {
      passed: { staleRejected: 2, competitor: 0, original: 2, blocked: 4, writes: 0, restart: 2, transfer: 2, oldOwner: 0 },
    },
  },
  office: {
    TestZoneCodeOffice: { passed: { revoked: 2, sessions: 2, direct: 0 } },
    // The extension and ZoneCode, which had to register twice. Three records: the folder both apps used in turn, the
    // abandoned one, which was withdrawn, and the same folder again for a machine declared to be another one. Work was
    // left behind twice, each time accepted by the user. Both remaining grants cover two areas.
    TestZoneCodeOwnership: { passed: { steps: 15, hosts: 3, owners: 3, active: 2, accepted: 2, live: 4, direct: 0 } },
  },
  // Six processes in turn. Five have their own data, one is refused the data of another. Only the same process may take
  // the place of its old connection without a question to it.
  connection: {
    TestZoneCodeLocalOnly: { passed: { projects: 1, inputs: 1, movedResults: 1, parallelInputs: 0, pending: 0, requests: 0 } },
    TestZoneCodeConnection: { passed: { processes: 5, registered: 1, opened: 1, locked: 1, continued: 1, lateEnds: 1, askedFirst: 1,
      leftAlone: 2, refusedProofs: 1, successors: 1, paused: 1, resumed: 1, endedLogins: 1 } },
    TestZoneCodeCertificates: { passed: { accepted: 1, refused: 6, requests: 1 } },
    // Ten projects are open and three are granted. The second connection follows the one that was broken on purpose.
    TestZoneCodeProjects: { passed: { connections: 2, folders: 3, chats: 6, unshared: 7, mentions: 0, reads: 12, reopened: 1,
      lateWords: 4, lateAnswers: 4, edits: 1, withdrawn: 1, answered: 1, results: 2, recoveredSlot: 1, staleSlots: 6, continued: 1, inputs: 3, direct: 0 } },
    // 26 results that nobody could be told about when they came. Eight wait for the network, four for the return of their
    // account, whose number is all that another one sees, and two for the return of their folder. The user ends the delivery
    // of six. The other 18 and the two of the other account are saved, each once.
    TestZoneCodeUndelivered: { passed: { resumed: 8, hidden: 4, kept: 4, returned: 2, ended: 6, saved: 18, direct: 0 } },
  },
  // The third connection replaces one that is still open. Every opening mounts the folder again.
  reconnect: { TestZoneCodeReconnect: { passed: { opens: 2, replaced: 1, closes: 2, attaches: 3, statuses: 8, inputs: 1, parallelInputs: 0 } } },
  batch: { TestZoneCodeBatch: { passed: { mounted: 3, areas: 6, lost: 1, recovered: 1, renewals: 6, late: 1, kept: 2, private: 0, inputs: 0 } } },
  waits: { TestZoneCodeApproval: { passed: { viewers:2, decisions:1, written:1, performed:1, refused:1, questions:0 } }, TestZoneCodeDesktopWait: { passed: { selected: 3, connections: 1, recovered: 1, duplicate: 1, approvals: 1, questions: 1, stopped: 1, answered: 1, inputs: 2, performed: 0, remoteAnswers: 0, direct: 0, saved: 2, refused: 2 } } },
  replies: { TestZoneCodeReplies: { passed: { main: 0, parallel: 1, saved: 1, direct: 0, details: 2, stale: 1, refused: 4 } } },
  task: { TestZoneCodeTaskFlow: { passed: { mainA: 1, mainB: 1, privateC: 1, oldRefused: 2, replays: { min: 1 }, unique: 2, notices: 2, ledger: 2, direct: 0 } } },
  cross: { TestZoneCodeCross: { passed: { replies: { min: 106 }, questions: 1, previews: 0, inputs: 14, parallelInputs: 0, toolStarts:1, toolClears:1 } } },
  photos: {
    TestZoneCodeCross: { passed: { replies: { min: 25 }, questions: 0, previews: { min: 8 }, inputs: 2, parallelInputs: 0, staged: 9, expired: 1 } },
    TestZoneCodePhotoSiblings: { passed: { bytes: {min: 500000}, progress: 24, stopped: 1, renewed: 1, uploaded: 1, stopMs: {min: 0,max: 4999}, renewMs: {min: 0,max: 4999} } },
  },
  reports: { TestZoneCodeReports: { passed: { frames: 9, unique: 8, notices: 8, pushes: 7, inputs: 8, parallelInputs: 1, restarts: 1, conflicts: 4 } },
    TestZoneCodeLegacyReceipts: { passed: { completed: 2, metadata: 1, receipts: 2, saved: 8, conflicts: 2 } } },
  r0: {
    TestZoneCodeR0LegacyRoutes: { passed: { accepted: 24, rejected: 9, distinct: 10, splitAliases: 3,
      absentCapabilities: 4, forwarded: 4, wrongRelayRejected: 4, returned: 4, wireDecoded: 4, rewritten: 0, direct: 0 } },
    TestZoneCodeR0SlowWrite: { passed: { storeLocked: 0, statusLocked: 0, earlyStop: 1, earlyRenew: 1,
      stops: 1, stopAck: 1, renewed: 1, saved: 1, saveMs: { min: 200 }, forwardMs: { min: 0 },
      stopMs: { min: 0 }, renewMs: { min: 0 } } },
  },
  hub: {
    [hubCases.routes]: { passed: { owners: 1, viewers: 2, routes: 4, opens: 1, closes: 1, attach: 2, collisions: 2,
      deliveries: 4, busy: 4, misrouted: 0, direct: 0, saved: 4, terminal: 4, mainInputs: 2, parallelInputs: 2,
      lane0Inputs: 1, lane1Inputs: 1, lane2Inputs: 1, lane3Inputs: 1 } },
    // A is opened, closed and opened again, B once. After B's 103 the reopened A starts at 104. Its old status, attach,
    // detach and reply are refused, and so are two changes of a viewer that has not read the new opening. B's viewer
    // finishes the edit it began before.
    [hubCases.remount]: { passed: { owners: 1, viewers: 2, routes: 4, opens: 1, closes: 1, attach: 3, detach: 1,
      firstSeq: 104, pendingEnded: 2, lateRejected: 4, viewRejected: 2, aReplies: 2, bReplies: 2, bRenewed: 1,
      editChecked: 1, misrouted: 0, direct: 0, mainInputs: 0, parallelInputs: 0 } },
    // 300 results and two stopped tasks, each announced once to both pages. The connections are the first one, one after the
    // user's pause, and one after a break. The counting on both sides runs ten times as fast, and all times are given as if it
    // did not. On a busy computer the phones ask less often, so the least numbers are far below the usual ones. The upper limits
    // are the rules: the most frames of each kind in one window, and how long a stop or a registration may take.
    [hubCases.backlog]: { passed: { connections: 3, folders: 3, results: 302, ledger: 302, notices: 604, stopped: 2, direct: 0,
      childInputs: 2, otherInputs: 0, cancelled: 2, registeredAreas: 18,
      lost: { min: 20 }, reports: { min: 322, max: 400 }, onTheirWay: 2, together: { min: 2, max: 4 }, looks: { min: 100 }, busy: { min: 20 },
      changes: { min: 60 }, refused: { min: 0 }, stopPeak: { min: 1, max: 40 }, changePeak: { min: 1, max: 30 }, lookPeak: { min: 1, max: 30 },
      statusPeak: { min: 1, max: 120 }, resultPeak: { min: 10, max: 60 }, peak: { min: 60, max: 220 },
      stopMs: { min: 1, max: 10000 }, silenceMs: { min: 1000, max: 89999 } } },
    [hubCases.grouping]: { unsupported: { sameOwners: 2, differentOwners: 2, sameReads: 2, differentReads: 2,
      bindings: 4, cancelChecks: 2, unconfirmedRejected: 2, relationRejected: 2, correctionRejected: 1,
      staleRejected: 4, readRejected: 4, replaceRejected: 2, unresolvedRetained: 2, newCommands: 0, hostBindingV1: 0 } },
  },
};

export function selectProbe(argv) {
  const modes = argv.filter(arg => ['--office', '--connection', '--reconnect', '--cross', '--task', '--batch', '--waits', '--replies', '--photos', '--reports', '--hub', '--r0'].includes(arg));
  const cases = argv.filter(arg => arg.startsWith('--case='));
  const mode = modes[0]?.slice(2) ?? 'ownership';
  const strict = argv.includes('--require-persistent');
  const pick = cases[0]?.slice(7);
  if (modes.length > 1 || cases.length > 1 || (strict && mode !== 'ownership') ||
      (cases.length && (mode !== 'hub' || !Object.hasOwn(hubCases, pick))) ||
      argv.length !== modes.length + cases.length + Number(strict)) {
    throw new Error('Choose one probe; --case=routes|remount|backlog|grouping requires --hub; --require-persistent is ownership only');
  }
  const expected = pick ? { [hubCases[pick]]: evidence.hub[hubCases[pick]] } : evidence[mode];
  const tests = [...new Set(Object.keys(expected).map(name => name.split('/')[0]))];
  const native = !['ownership', 'r0'].includes(mode) && (mode !== 'hub' || pick !== 'grouping');
  const files = ['fixture', mode === 'photos' ? 'cross' : mode];
  if (mode === 'photos') files.push('photos');
  if (mode === 'replies' || mode === 'waits') files.push('task');
  if (['task', 'replies', 'waits'].includes(mode)) files.push('connection', 'projects', 'cross', 'reports');
  if (mode === 'batch') files.push('connection', 'projects', 'backlog');
  if (mode === 'connection') files.push('projects', 'undelivered');
  if (mode === 'r0') files.push('hub');
  if (mode === 'hub' || mode === 'r0') files.push('hub_native');
  // The backlog is reported by the real connection, so it needs the network and the phones of the connection probe.
  if (tests.includes(hubCases.backlog)) files.push('connection', 'projects', 'backlog');
  return { mode, strict, tests, expected, native, files };
}

// Overlay sources and targets are fixed by the selected suite, never by user-supplied paths.
export async function prepareOverlay(probe, server) {
  const cwd = await realpath(server);
  const control = join(cwd, 'internal', 'control');
  const manifest = await readFile(join(cwd, 'go.mod'), 'utf8');
  if (!/^module lls\.dev\/remote-workspace\s*$/m.test(manifest) ||
      await realpath(control) !== control || !(await lstat(join(control, 'control_test.go'))).isFile()) {
    throw new Error('Unexpected controller module or fixture');
  }
  const Replace = {};
  for (const file of probe.files) {
    const source = join(here, `${file}_test.go`);
    const target = join(control, `zonecode_${file}_probe_test.go`);
    if (!(await lstat(source)).isFile()) throw new Error('Missing regular overlay source');
    try {
      await lstat(target);
      throw new Error('Refusing to shadow an existing controller test');
    } catch (error) {
      if (error.code !== 'ENOENT') throw error;
    }
    Replace[target] = source;
  }
  const scratch = await mkdtemp(join(tmpdir(), 'zonecode-owner-'));
  const overlay = join(scratch, 'overlay.json');
  const dispose = () => rm(scratch, { recursive: true, force: true });
  try {
    await writeFile(overlay, JSON.stringify({ Replace }), { flag: 'wx', mode: 0o600 });
    return { cwd, control, scratch, overlay, dispose };
  } catch (error) {
    await dispose();
    throw error;
  }
}

// go test -json has a separate lifecycle for the package, top-level tests and
// subtests. A PASS without a matching measured scenario is never evidence.
export function assertEvidence(report, expected) {
  if (report.error) throw report.error;
  assert.equal(report.signal ?? null, null, 'controller test interrupted');
  assert.equal(report.status, 0, 'controller test failed');
  const wanted = new Set(Object.keys(expected));
  for (const name of Object.keys(expected)) wanted.add(name.split('/')[0]);
  const started = new Set(), finished = new Set(), rows = new Map(), gaps = new Set();
  let packagePassed = false;
  for (const line of report.stdout.trim().split('\n')) {
    const { Package, Action, Test, Output } = JSON.parse(line);
    assert.equal(Package, pkg, 'unexpected package');
    assert(!packagePassed && Action !== 'fail' && Action !== 'skip', 'failed, skipped or late event');
    if (!Test) {
      if (Action === 'pass') packagePassed = true;
      continue;
    }
    assert(wanted.has(Test), 'unexpected test');
    if (Action === 'run') {
      assert(!started.has(Test), `duplicate run: ${Test}`);
      started.add(Test);
      continue;
    }
    assert(started.has(Test) && !finished.has(Test), `invalid lifecycle: ${Test}`);
    if (Action === 'pass') finished.add(Test);
    if (Action === 'output' && Output?.includes('GAP:')) gaps.add(Test);
    if (Action !== 'output' || !Output?.includes('ZC_EVIDENCE')) continue;
    const match = /^\s*(?:\S+\.go:\d+: )?ZC_EVIDENCE (passed|gap|unsupported) (\{.*\})$/.exec(Output.trim());
    assert(match && !rows.has(Test), `invalid or duplicate evidence: ${Test}`);
    const [, outcome, raw] = match;
    const rules = expected[Test]?.[outcome];
    assert(rules, `unexpected ${outcome}: ${Test}`);
    const counts = JSON.parse(raw);
    assert.equal(JSON.stringify(counts), raw, `noncanonical counters: ${Test}`);
    assert.deepEqual(Object.keys(counts).sort(), Object.keys(rules).sort(), `incomplete counters: ${Test}`);
    for (const [name, rule] of Object.entries(rules)) {
      const n = counts[name];
      assert(Number.isSafeInteger(n) && (typeof rule === 'number' ? n === rule : n >= rule.min && n <= (rule.max ?? n)),
        `${Test}: incorrect ${name} (${n})`);
    }
    rows.set(Test, { test: Test, outcome, counts });
  }
  assert(packagePassed && wanted.size > 0, 'missing package completion');
  assert.deepEqual(finished, wanted, 'incomplete test selection');
  assert.equal(rows.size, Object.keys(expected).length, 'missing scenario evidence');
  for (const name of gaps) {
    assert([...rows].some(([test, row]) => row.outcome === 'gap' && (test === name || test.startsWith(`${name}/`))),
      'unaccounted GAP in controller evidence');
  }
  return [...rows.values()];
}

// A baseline can finish successfully without measuring a feature. Keep these
// counts distinct in the optional controller report (never count Go PASS lines).
export function probeCounts(output) {
  const counts = { passed: 0, failed: 0, skipped: 0, gaps: 0 };
  const seen = new Set();
  for (const [, raw] of output.matchAll(/^ZC_PROBE (.+)$/gm)) {
    const row = JSON.parse(raw);
    assert(typeof row.test === 'string' && row.test.startsWith('TestZoneCode') && !seen.has(row.test));
    seen.add(row.test);
    if (row.outcome === 'passed') counts.passed++;
    else if (row.outcome === 'unsupported') counts.skipped++;
    else if (row.outcome === 'gap') counts.gaps++;
    else throw new Error('unknown probe outcome');
  }
  return seen.size ? counts : null;
}

export function requirePersistent(rows) {
  if (!rows.some(row => row.test === `${owner}/reconnect/competitor-first` && row.outcome === 'passed') ||
      rows.some(row => row.outcome !== 'passed')) {
    throw new Error('M5.2 blocked: directory owner not proven across disconnect; dispatch stays disabled');
  }
}

function nativeBinary() {
  const report = execFileSync('cargo', ['test', '--locked', '--offline', '--manifest-path', 'src-tauri/Cargo.toml',
    '--lib', '--no-run', '--message-format=json'], { cwd: root, encoding: 'utf8', maxBuffer: 16 * 1024 * 1024 });
  const binary = report.trim().split('\n').map(line => JSON.parse(line)).find(row =>
    row.reason === 'compiler-artifact' && row.target.name === 'zonecode' && row.profile.test && row.executable);
  if (!binary) throw new Error('Missing native test client');
  return binary.executable;
}

export function isolatedEnv(scratch, caches, probe) {
  const env = { PATH: process.env.PATH, HOME: scratch, TMPDIR: scratch, TEMP: scratch, TMP: scratch,
    GOWORK: 'off', GOENV: 'off', GOPROXY: 'off', GOTOOLCHAIN: 'local', GOTELEMETRY: 'off',
    GOCACHE: caches.GOCACHE, GOMODCACHE: caches.GOMODCACHE };
  if (probe.mode === 'photos') env.ZONECODE_PHOTO_CHECK = '1';
  if (process.platform === 'win32') Object.assign(env, { SystemRoot: process.env.SystemRoot, USERPROFILE: scratch });
  return env;
}

export async function run(argv) {
  const probe = selectProbe(argv);
  const server = process.env.ZONECODE_CONTROL_DIR;
  if (!server) throw new Error('Set ZONECODE_CONTROL_DIR to the local controller Go module (server directory).');
  const { cwd, control, scratch, overlay, dispose } = await prepareOverlay(probe, server);
  try {
    // Discover only cached dependencies outside the controller, never inherit
    // GOFLAGS, credentials, proxy settings or a developer's HOME in the probe.
    const caches = JSON.parse(execFileSync('go', ['env', '-json', 'GOCACHE', 'GOMODCACHE'], {
      cwd: root, encoding: 'utf8', env: { ...process.env, GOFLAGS: '', GOWORK: 'off', GOPROXY: 'off', GOTOOLCHAIN: 'local' },
    }));
    const env = isolatedEnv(scratch, caches, probe);
    if (probe.mode === 'r0' || probe.mode === 'batch') {
      const samples = probe.mode === 'batch' ? ['mount-batch-v1.json'] : ['remote-office-v1.json', 'directory-key-v1.json'];
      for (const sample of samples) {
        const copy = join(control, 'testdata', sample);
        if (!(await lstat(copy)).isFile() || await realpath(copy) !== copy ||
            !(await readFile(copy)).equals(await readFile(join(here, sample)))) {
          throw new Error(`Controller fixture ${sample} differs from desktop v1`);
        }
      }
    }
    if (probe.native) env.ZONECODE_OFFICE_TEST_BINARY = nativeBinary();
    for (const file of ['socket.go', 'live_status.go', 'remote_queue.go', 'http.go']) {
      const hash = createHash('sha256').update(await readFile(join(control, file))).digest('hex');
      console.log(`${file} ${hash}`);
    }
    const timeout = probe.tests.includes(hubCases.backlog) ? '400s' : ['connection', 'task'].includes(probe.mode) ? '120s' : '60s';
    const result = spawnSync('go', ['test', '-mod=readonly', `-overlay=${overlay}`, '-race',
      '-count=1', `-timeout=${timeout}`, '-json', `-run=^(${probe.tests.join('|')})$`, './internal/control'],
    { cwd, env, encoding: 'utf8', timeout: 460000, maxBuffer: 16 * 1024 * 1024 });
    if (result.status !== 0) {
      // Exclude server diagnostics, connection IDs and native transcripts.
      for (const line of (result.stdout ?? '').split('\n')) {
        if (!line) continue;
        let event;
        try { event = JSON.parse(line); } catch { continue; }
        if (event.Action === 'fail' && event.Test) console.error(`FAILED ${event.Test}`);
        if (event.Action === 'build-output' || /^\s*zonecode_\w+_test\.go:\d+: /.test(event.Output ?? '')) {
          console.error(event.Output.trim());
        }
      }
      if (result.stderr) console.error(result.stderr.trim());
    }
    const rows = assertEvidence(result, probe.expected);
    for (const row of rows) console.log('ZC_PROBE ' + JSON.stringify(row));
    for (const row of rows.filter(row => row.outcome === 'gap')) console.log(`GAP: ${row.test}`);
    if (probe.strict) requirePersistent(rows);
  } finally {
    await dispose();
  }
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  await run(process.argv.slice(2));
}
