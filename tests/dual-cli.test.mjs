import assert from 'node:assert/strict';
import { test } from 'node:test';
import { createCliProbe } from './fixtures/cli-probe.mjs';

// Synthetic routing labels understood by the CLI under test. No outgoing provider calls.
const sonnet = 'claude-sonnet-4-6';
const opus = 'claude-opus-4-6';
const haiku = 'claude-haiku-4-5-20251001';

test('two real CLIs share a cwd, not context, model changes or cancellation', { timeout: 90000 }, async t => {
  const { openArea, processCounts } = await createCliProbe(t);
  const main = await openArea('main', sonnet, haiku);
  const parallel = await openArea('parallel', opus, sonnet);
  const initial = [main.pid, parallel.pid];
  assert.notEqual(main.sessionId, parallel.sessionId);
  assert.notEqual(...initial);
  assert.deepEqual(processCounts(), { live: 2, peak: 2 });

  // Both requests must reach their own local sink before either is allowed to finish.
  const [a, b] = await Promise.all([main.begin('A1'), parallel.begin('B1')]);
  assert.equal(main.select('normal', opus), 'next-request');
  assert.equal(parallel.select('taskFlow', haiku), 'next-request');
  assert.equal(a.request.model, sonnet);
  assert.equal(b.request.model, opus);
  await main.finish(a);
  await parallel.finish(b);

  // Change the model and switch to the workflow route inside one area while its peer is busy.
  const held = await parallel.begin('B2', 'taskFlow');
  await main.finish(await main.begin('A2'));
  await main.finish(await main.begin('A3', 'taskFlow'));
  const ordinary = await main.begin('A4');
  assert.deepEqual([main.pid, parallel.pid], initial);
  assert.deepEqual(main.requests.map(r => r.model), [sonnet, opus, haiku, opus]);
  assert.equal(parallel.requests.length, 2);

  // Force a restart-only configuration change. A busy area must not be replaced.
  assert.equal(main.select('normal', sonnet, true), 'after-idle-restart');
  assert.equal(await main.restartIfIdle(), false);
  assert.equal(main.pid, initial[0]);
  await main.finish(ordinary);
  assert.equal(await main.restartIfIdle(), true);
  assert.notEqual(main.pid, initial[0]);
  assert.equal(parallel.pid, initial[1]);
  const restoredMain = await main.begin('A5');
  assert.equal(restoredMain.request.model, sonnet);
  await parallel.finish(held);

  const last = await parallel.begin('B3');
  assert.equal(last.request.model, opus);
  assert.equal(parallel.select('normal', haiku, true), 'after-idle-restart');
  assert.equal(await parallel.restartIfIdle(), false);
  await parallel.finish(last);
  assert.equal(await parallel.restartIfIdle(), true);
  assert.notEqual(parallel.pid, initial[1]);
  assert.equal(main.pid, restoredMain.pid);
  const restoredParallel = await parallel.begin('B4');
  assert.equal(restoredParallel.request.model, haiku);
  await main.finish(restoredMain);
  await parallel.finish(restoredParallel);
  assert.deepEqual(processCounts(), { live: 2, peak: 2 });

  // Switch and cancel in both directions. A stale stop must not hit a later turn.
  const [toStop, survivor] = await Promise.all([main.begin('A6'), parallel.begin('B5')]);
  assert.equal(await main.stop(ordinary), false);
  assert.equal(await main.stop(survivor), false);
  assert.equal(await main.stop(toStop), true);
  assert.equal(parallel.pid, survivor.pid);
  await parallel.finish(survivor);
  const [next, otherStop] = await Promise.all([main.begin('A7'), parallel.begin('B6')]);
  assert.equal(await main.stop(toStop), false);
  assert.equal(await parallel.stop(otherStop), true);
  assert.equal(main.pid, next.pid);
  await main.finish(next);
  assert.deepEqual(main.requests.map(r => r.model), [sonnet, opus, haiku, opus, sonnet, sonnet, sonnet]);
  assert.deepEqual(parallel.requests.map(r => r.model), [opus, haiku, opus, haiku, haiku, haiku]);
  assert.deepEqual(processCounts(), { live: 2, peak: 2 });
  t.diagnostic(`set_model validation only: main=${JSON.stringify(main.modelChecks)} parallel=${JSON.stringify(parallel.modelChecks)}`);
  const codes = await Promise.all([main.close(), parallel.close()]);
  t.diagnostic(`exit codes: ${codes.join(', ')}; requests 7 + 6; peak 2; live ${processCounts().live}`);
  assert.deepEqual(processCounts(), { live: 0, peak: 2 });
});
