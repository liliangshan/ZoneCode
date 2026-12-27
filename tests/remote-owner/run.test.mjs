import assert from 'node:assert/strict';
import { mkdtemp, mkdir, readFile, readdir, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { basename, join } from 'node:path';
import { test } from 'node:test';
import { assertEvidence, isolatedEnv, prepareOverlay, probeCounts, requirePersistent, selectProbe } from './run.mjs';

const pkg = 'lls.dev/remote-workspace/internal/control';
const event = (Action, Test, Output) => ({ Package: pkg, Action, Test, Output });
const report = events => ({ status: 0, stdout: events.map(row => JSON.stringify(row)).join('\n') });
const marker = (test, state, counts) => event('output', test,
  `    fixture_test.go:23: ZC_EVIDENCE ${state} ${JSON.stringify(counts)}\n`);

/** The smallest counters that meet these rules. */
const least = rules => Object.fromEntries(Object.entries(rules).map(([name, rule]) => [name, rule.min ?? rule]));

function scenario(name, counts, outcome = 'passed') {
  return [event('run', name), marker(name, outcome, counts), event('pass', name)];
}

test('only allowlisted, unambiguous controller probes can run', () => {
  assert.equal(selectProbe([]).mode, 'ownership');
  assert.equal(selectProbe(['--require-persistent']).strict, true);
  assert.deepEqual(selectProbe(['--photos']).files, ['fixture', 'cross', 'photos']);
  assert.deepEqual(selectProbe(['--connection']).files, ['fixture', 'connection', 'projects', 'undelivered']);
  assert.deepEqual(selectProbe(['--batch']).files, ['fixture', 'batch', 'connection', 'projects', 'backlog']);
  assert.deepEqual(selectProbe(['--waits']).files, ['fixture', 'waits', 'task', 'connection', 'projects', 'cross', 'reports']);
  assert.deepEqual(selectProbe(['--replies']).files, ['fixture', 'replies', 'task', 'connection', 'projects', 'cross', 'reports']);
  assert.deepEqual(selectProbe(['--task']).files, ['fixture', 'task', 'connection', 'projects', 'cross', 'reports']);
  for (const mode of ['office', 'connection', 'reconnect', 'photos', 'cross', 'task', 'replies', 'waits', 'batch', 'reports']) {
    assert.equal(selectProbe([`--${mode}`]).native, true);
  }
  const hub = selectProbe(['--hub']);
  assert.equal(hub.native, true);
  assert.equal(selectProbe(['--hub', '--case=routes']).native, true);
  assert.equal(selectProbe(['--hub', '--case=backlog']).native, true);
  assert.equal(selectProbe(['--hub', '--case=remount']).native, true);
  assert.equal(selectProbe(['--hub', '--case=grouping']).native, false);
  assert.deepEqual(['routes', 'remount', 'backlog', 'grouping'].flatMap(name =>
    selectProbe(['--hub', `--case=${name}`]).tests), hub.tests);
  for (const args of [['--bad'], ['--cross', '--photos'], ['--office', '--office'], ['--hub', '--require-persistent'],
    ['--require-persistent', '--require-persistent'], ['--case=routes'], ['--hub', '--case=../cross'],
    ['--hub', '--case=routes', '--case=routes'], ['--hub', '--case=constructor']]) {
    assert.throws(() => selectProbe(args), /Choose one/);
  }
});

test('overlay includes only selected regular files and cannot shadow an existing test', async t => {
  const dir = await mkdtemp(join(tmpdir(), 'zc-overlay-test-'));
  t.after(() => rm(dir, { recursive: true, force: true }));
  const control = join(dir, 'internal/control');
  await mkdir(control, { recursive: true });
  await writeFile(join(control, 'control_test.go'), 'package control\n');
  const manifest = join(dir, 'go.mod');
  const probe = selectProbe(['--hub']);
  await writeFile(manifest, 'module different\n');
  await assert.rejects(prepareOverlay(probe, dir), /Unexpected controller/);
  await writeFile(manifest, 'module lls.dev/remote-workspace\n');
  const a = await prepareOverlay(probe, dir);
  try {
    const { Replace } = JSON.parse(await readFile(a.overlay, 'utf8'));
    const files = ['fixture', 'hub', 'hub_native', 'connection', 'projects', 'backlog'];
    assert.deepEqual(Object.keys(Replace).map(f => basename(f)), files.map(name => `zonecode_${name}_probe_test.go`));
    assert.deepEqual(Object.values(Replace).map(f => basename(f)), files.map(name => `${name}_test.go`));
    assert.deepEqual(selectProbe(['--hub', '--case=routes']).files, files.slice(0, 3));
    assert.deepEqual(await readdir(control), ['control_test.go']);
    const caches = { GOCACHE: 'gc', GOMODCACHE: 'gm', SECRET: 'not inherited' };
    const env = isolatedEnv(a.scratch, caches, probe);
    assert.equal(env.GOPROXY, 'off');
    assert.equal(env.GOWORK, 'off');
    assert.equal(env.GOTOOLCHAIN, 'local');
    assert.equal(env.HOME, a.scratch);
    assert.equal(env.TMPDIR, a.scratch);
    assert.equal(env.SECRET, undefined);
    assert.equal(env.ZONECODE_PHOTO_CHECK, undefined);
    assert.equal(isolatedEnv(a.scratch, caches, selectProbe(['--photos'])).ZONECODE_PHOTO_CHECK, '1');
    for (const target of Object.keys(Replace).reverse()) {
      await writeFile(target, 'existing');
      await assert.rejects(prepareOverlay(probe, dir), /shadow/);
      assert.equal(await readFile(target, 'utf8'), 'existing');
    }
  } finally {
    await a.dispose();
  }
  await assert.rejects(readFile(a.overlay), { code: 'ENOENT' });
});

test('no PASS by exit alone, partial output, skipped scenario or invalid counts', () => {
  const { expected, tests: [name] } = selectProbe(['--reconnect']);
  const counts = { opens: 2, replaced: 1, closes: 2, attaches: 3, statuses: 8, inputs: 1, parallelInputs: 0 };
  const [start, proof, end] = scenario(name, counts);
  const done = event('pass');
  const good = report([start, proof, end, done]);
  assert.equal(assertEvidence(good, expected)[0].outcome, 'passed');
  for (const invalid of [
    { ...good, status: 1 }, { ...good, signal: 'SIGTERM' }, { ...good, error: new Error('timeout') },
    { status: 0, stdout: '--- PASS: TestZoneCodeReconnect (0.01s)' },
    report([done]), report([start, proof, end]), report([start, end, done]),
    report([start, event('output', name, 'GAP: unexpected failure'), proof, end, done]),
    report([start, proof, proof, end, done]), report([start, proof, event('skip', name), done]),
    report([start, proof, event('fail', name), done]), report([start, { ...proof, Package: 'other' }, end, done]),
    report([start, { ...proof, Test: name + '/other' }, end, done]), report([start, proof, done]),
    ...[{ ...counts, inputs: 0 }, { ...counts, parallelInputs: 1 }, { ...counts, statuses: '8' }, { ...counts, replaced: 0 },
      { ...counts, opens: 1.5 }, { ...counts, extra: 0 }, { ...counts, inputs: undefined }]
      .map(c => report([...scenario(name, c), done])),
  ]) assert.throws(() => assertEvidence(invalid, expected));
});

test('D01 requires an actual private input, its moved result and zero attempts at the controller', () => {
  const { expected } = selectProbe(['--connection']);
  const name = 'TestZoneCodeLocalOnly';
  const counts = { projects:1, inputs:1, movedResults:1, parallelInputs:0, pending:0, requests:0 };
  const check = delta => assertEvidence(report([...scenario(name, {...counts,...delta}), event('pass')]), {[name]: expected[name]});
  assert.equal(check({}).length, 1);
  for (const key of Object.keys(counts)) assert.throws(()=>check({[key]:counts[key] ? 0 : 1}), /incorrect/);
  assert.throws(()=>check({inputs:2}),/incorrect/);
});

test('D10 requires recovery of only the missing item and no work or private disclosure', () => {
  const { tests: [name], expected } = selectProbe(['--batch']);
  const good = {mounted:3, areas:6, lost:1, recovered:1, renewals:6, late:1, kept:2, private:0, inputs:0};
  const check = changes => assertEvidence(report([...scenario(name, { ...good, ...changes }), event('pass')]), expected);
  assert.equal(check({})[0].outcome, 'passed');
  for (const key of Object.keys(good)) assert.throws(() => check({ [key]: good[key] ? good[key]-1 : 1 }), /incorrect/);
});

test('cross requires exactly one tool start and clear, with no extra input on a duplicate callback',()=>{
  const {tests:[name],expected}=selectProbe(['--cross']);
  const good={replies:106,questions:1,previews:0,inputs:14,parallelInputs:0,toolStarts:1,toolClears:1};
  const check=changes=>assertEvidence(report([...scenario(name,{...good,...changes}),event('pass')]),expected);
  assert.equal(check({}).length,1);
  for(const changes of [{inputs:15},{toolStarts:0},{toolClears:0},{replies:105}])assert.throws(()=>check(changes),/incorrect/);
});

test('D08 requires restart, no duplicate notice, conflicts and both legacy arrival orders', () => {
  const {tests:[native,legacy],expected}=selectProbe(['--reports']);
  const a={frames:9,unique:8,notices:8,pushes:7,inputs:8,parallelInputs:1,restarts:1,conflicts:4};
  const b={completed:2,metadata:1,receipts:2,saved:8,conflicts:2};
  const check=(x,y)=>assertEvidence(report([...scenario(native,{...a,...x}),...scenario(legacy,{...b,...y}),event('pass')]),expected);
  assert.equal(check().length,2);
  for (const key of Object.keys(a)) assert.throws(()=>check({[key]:a[key]+1}),/incorrect/);
  for (const key of Object.keys(b)) assert.throws(()=>check({},{[key]:b[key]-1}),/incorrect/);
  assert.throws(()=>assertEvidence(report([...scenario(native,a),event('pass')]),expected));
});

test('photo evidence requires expiry and both sibling confirmations inside a real upload', () => {
  const {tests:[cross,siblings],expected}=selectProbe(['--photos']);
  const handoff={replies:25,questions:0,previews:8,inputs:2,parallelInputs:0,staged:9,expired:1};
  const slow={bytes:786419,progress:24,stopped:1,renewed:1,uploaded:1,stopMs:1,renewMs:4};
  const check=(a,b)=>assertEvidence(report([...scenario(cross,{...handoff,...a}),...scenario(siblings,{...slow,...b}),event('pass')]),expected);
  assert.equal(check().length,2);
  for(const bad of [{expired:0},{staged:8},{inputs:3},{parallelInputs:1},{previews:7}])assert.throws(()=>check(bad),/incorrect/);
  for(const key of ['bytes','progress','stopped','renewed','uploaded'])assert.throws(()=>check({},{[key]:0}),/incorrect/);
  assert.throws(()=>assertEvidence(report([...scenario(cross,handoff),event('pass')]),expected));
});

test('D23 requires one input per task, a recovered parallel reply and no remote decision or pending write', () => {
  const { tests: [approval,name], expected } = selectProbe(['--waits']);
  const good = { selected: 3, connections: 1, recovered: 1, duplicate: 1, approvals: 1, questions: 1, stopped: 1,
    answered: 1, inputs: 2, performed: 0, remoteAnswers: 0, direct: 0, saved: 2, refused: 2 };
  const approvalCounts={viewers:2,decisions:1,written:1,performed:1,refused:1,questions:0};
  const check = (changes,other={}) => assertEvidence(report([...scenario(approval,{...approvalCounts,...other}),...scenario(name, { ...good, ...changes }), event('pass')]), expected);
  assert.equal(check({}).length,2);
  for (const key of Object.keys(approvalCounts)) assert.throws(()=>check({},{[key]:approvalCounts[key]+1}),/incorrect/);
  for (const key of Object.keys(good)) assert.throws(() => check({ [key]: good[key] ? good[key]-1 : 1 }), /incorrect/);
  assert.throws(() => check({ inputs: 3 }), /incorrect/);
});

test('reply evidence requires both authenticated readers, no replay and all stale or foreign refusals', () => {
  const { tests: [name], expected } = selectProbe(['--replies']);
  const good = { main: 0, parallel: 1, saved: 1, direct: 0, details: 2, stale: 1, refused: 4 };
  const check = changes => assertEvidence(report([...scenario(name, { ...good, ...changes }), event('pass')]), expected);
  assert.equal(check({})[0].outcome, 'passed');
  for (const key of Object.keys(good)) assert.throws(() => check({ [key]: good[key] ? good[key]-1 : 1 }), /incorrect/);
  assert.throws(() => check({ parallel: 2 }), /incorrect/);
});

test('task flow requires actual per-area inputs, both legacy refusals and exactly one outcome per task', () => {
  const { tests: [name], expected } = selectProbe(['--task']);
  const good = { mainA: 1, mainB: 1, privateC: 1, oldRefused: 2, replays: 1, unique: 2, notices: 2, ledger: 2, direct: 0 };
  const check = changes => assertEvidence(report([...scenario(name, { ...good, ...changes }), event('pass')]), expected);
  assert.equal(check({})[0].outcome, 'passed');
  for (const key of Object.keys(good)) assert.throws(() => check({ [key]: good[key] ? 0 : 1 }), /incorrect/);
  for (const key of ['mainA', 'mainB', 'privateC', 'unique', 'ledger', 'notices']) {
    assert.throws(() => check({ [key]: good[key] + 1 }), /incorrect/);
  }
});

test('ownership requires every exact subtest, including positive recovery and explicit transfer', () => {
  const { tests: [name], expected } = selectProbe(['--require-persistent']);
  const online = { main: 1, parallel: 1, blocked: 8, wrongRecipient: 0 };
  const reconnect = `${name}/reconnect`;
  const run = (outcome, counts) => assertEvidence(report([
    event('run', name), ...['extension-first', 'zonecode-first', 'simultaneous'].flatMap(k => scenario(`${name}/${k}`, online)),
    event('run', reconnect), marker(reconnect, 'passed', online), ...scenario(`${reconnect}/competitor-first`, counts, outcome),
    event('pass', reconnect), event('pass', name), event('pass'),
  ]), expected);
  const base = { staleRejected: 2, blocked: 4, writes: 0, competitor: 0, original: 2 }, proven = { ...base, restart: 2, transfer: 2, oldOwner: 0 };
  // The guarantee exists now, so what used to be a measured gap is a failure.
  for (const [outcome, counts] of [['gap', { ...base, competitor: 1, original: 0 }], ['unsupported', base], ['gap', proven], ['passed', base]]) {
    assert.throws(() => run(outcome, counts));
  }
  for (const [name, bad] of Object.entries({ competitor: 1, original: 0, staleRejected: 1, blocked: 3, writes: 1, restart: 1, transfer: 1, oldOwner: 1 })) {
    assert.throws(() => run('passed', { ...proven, [name]: bad }), /incorrect/);
  }
  const rows = run('passed', proven);
  requirePersistent(rows);
  assert.throws(() => requirePersistent(rows.slice(0, -1)), /M5.2 blocked/);
  assert.throws(() => requirePersistent(rows.map((row, i) => i ? row : { ...row, outcome: 'gap' })), /M5.2 blocked/);
});

test('hub requires the measured outcome and rejects missing or shifted per-case counters', () => {
  for (const [key, outcome, changes] of [
    ['routes', 'passed', { busy: 3, deliveries: 5, lane2Inputs: 0, saved: 3, terminal: 3, misrouted: 1 }],
    ['remount', 'passed', { firstSeq: 1, pendingEnded: 1, lateRejected: 3, viewRejected: 1, bReplies: 1, detach: 0 }],
    // More than the shares, the limits on their way and the deadlines of the scheduler allow. Fewer frames than expected
    // would mean that nothing was measured.
    ['backlog', 'passed', { connections: 4, results: 301, ledger: 310, notices: 620, stopped: 0, onTheirWay: 3, together: 5, lost: 0,
      childInputs: 3, otherInputs: 1, cancelled: 1, registeredAreas: 17,
      busy: 0, reports: 401, stopPeak: 41, changePeak: 31, lookPeak: 31, statusPeak: 121, resultPeak: 61, peak: 221,
      stopMs: 10001, silenceMs: 90000 }],
    ['grouping', 'unsupported', { sameOwners: 1, differentReads: 1, newCommands: 1, unresolvedRetained: 1 }],
  ]) {
    const { expected, tests: [name] } = selectProbe(['--hub', `--case=${key}`]);
    const counts = least(expected[name][outcome]);
    const verify = (data, state) => assertEvidence(report([...scenario(name, data, state), event('pass')]), expected);
    assert.equal(verify(counts, outcome)[0].outcome, outcome);
    for (const state of ['passed', 'unsupported', 'gap'].filter(state => state !== outcome)) {
      assert.throws(() => verify(counts, state), /unexpected/);
    }
    for (const [field, bad] of Object.entries(changes)) {
      assert.throws(() => verify({ ...counts, [field]: bad }, outcome), /incorrect/);
      assert.throws(() => verify({ ...counts, [field]: undefined }, outcome), /incomplete/);
    }
  }
});

test('R0 old-route and R1c pre-release evidence must both pass', () => {
  const probe = selectProbe(['--r0']);
  assert.equal(probe.native, false);
  assert.deepEqual(probe.files, ['fixture', 'r0', 'hub', 'hub_native']);
  for (const arg of ['--require-persistent', '--case=routes', '--hub', '--r0']) {
    assert.throws(() => selectProbe(['--r0', arg]), /Choose one/);
  }
  const [legacy, slow] = probe.tests;
  const timings = { storeLocked: 0, statusLocked: 0, earlyStop: 1, earlyRenew: 1, stops: 1, stopAck: 1,
    renewed: 1, saved: 1, saveMs: 201, forwardMs: 0, stopMs: 3, renewMs: 2 };
  const run = (changes = {}, outcome = 'passed', routes = {}) => assertEvidence(report([
    ...scenario(legacy, { ...probe.expected[legacy].passed, ...routes }),
    ...scenario(slow, { ...timings, ...changes }, outcome), event('pass'),
  ]), probe.expected);
  assert.deepEqual(run().map(row => row.outcome), ['passed', 'passed']);
  assert.throws(() => run({}, 'gap'), /unexpected/);
  for (const changes of [{ earlyStop: 0 }, { earlyRenew: 0 }, { storeLocked: 1 }, { statusLocked: 1 }, { saveMs: 199 }, { renewMs: -1 }, { stopAck: 0 }]) {
    assert.throws(() => run(changes), /incorrect/);
  }
  assert.throws(() => run({}, 'passed', { rewritten: 1 }), /incorrect/);
});

test('summaries distinguish measured routes, legacy gaps and unavailable capabilities', () => {
  const { expected, tests } = selectProbe(['--hub']);
  const rows = tests.flatMap(name => {
    const [[outcome, counts]] = Object.entries(expected[name]);
    return scenario(name, least(counts), outcome);
  });
  assert.throws(() => assertEvidence(report([...rows.slice(0, -3), event('pass')]), expected));
  const results = assertEvidence(report([...rows, event('pass')]), expected);
  const format = row => `ZC_PROBE ${JSON.stringify(row)}`;
  const lines = results.map(format);
  lines.push(format({ test: 'TestZoneCodeDirectoryOwnership/reconnect/competitor-first', outcome: 'gap' }));
  assert.deepEqual(probeCounts(lines.join('\n')), { passed: 3, failed: 0, skipped: 1, gaps: 1 });
  assert.equal(probeCounts('--- PASS: TestZoneCodeHubRoutes (0.01s)'), null);
  assert.throws(() => probeCounts([lines[0], ...lines].join('\n')));
});
