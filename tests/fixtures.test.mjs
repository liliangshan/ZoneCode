import assert from 'node:assert/strict';
import { spawn, spawnSync } from 'node:child_process';
import { once } from 'node:events';
import { appendFile, readFile, readdir, stat } from 'node:fs/promises';
import { basename, join } from 'node:path';
import { createInterface } from 'node:readline';
import { test } from 'node:test';
import { createSandbox } from './fixtures/sandbox.mjs';

/** Start all CLI processes with pipes and collect their actual input logs before cleanup. */
async function start(box, cwd, steps) {
  const { command, args, options, trace } = await box.prepareCli(cwd, steps);
  const child = spawn(command, args, { ...options, timeout: 10_000 });
  const closed = once(child, 'close');
  const frames = createInterface({ input: child.stdout })[Symbol.asyncIterator]();
  let errors = '';
  child.stderr.setEncoding('utf8').on('data', chunk => { errors += chunk; });

  /** Consume one event from the actual process, including events emitted in a single write. */
  async function read() {
    const event = await frames.next();
    assert.ok(!event.done, `Unexpected end of CLI output: ${errors}`);
    return JSON.parse(event.value);
  }

  /** Compare the process journal against exact sent lines, not a parent-side mock. */
  async function verifyTrace(expected) {
    const records = (await readFile(trace, 'utf8')).trimEnd().split('\n').map(line => JSON.parse(line));
    assert.deepEqual(records, expected.map((frame, index) => ({
      pid: child.pid, cwd, sequence: index + 1, input: JSON.stringify(frame),
    })));
    return records;
  }

  /** Release a process waiting for missing input, even after a failed assertion. */
  async function dispose() {
    if (child.exitCode === null && child.signalCode === null) child.kill();
    await closed;
  }

  return { child, closed, read, verifyTrace, dispose, errors: () => errors };
}

test('isolated twin projects: real stdin order, prompts, delayed output, duplicate result and exit', async t => {
  const box = await createSandbox();
  const [first, second] = box.projects;
  const processes = [];
  try {
    assert.equal(basename(first), basename(second));
    assert.notEqual(first, second);
    assert.deepEqual(await readdir(box.userData), []);
    assert.ok(!('NODE_OPTIONS' in box.env));
    const prompt = { type: 'user', id: 'A', text: '检查导航\n保留桌面版' };
    const answer = { type: 'answer', id: 'q1', text: 'Mobile' };
    const grant = { type: 'decision', id: 'p1', allow: true };
    const other = { type: 'user', id: 'X', text: 'Test only' };
    const a = await start(box, first, [
      { op: 'receive', type: 'user', id: 'A' },
      { op: 'delta', id: 'A', text: 'First' },
      { op: 'question', id: 'q1', text: 'Which viewport?' },
      { op: 'receive', type: 'answer', id: 'q1' },
      { op: 'permission', id: 'p1', text: 'Read navigation?' },
      { op: 'receive', type: 'decision', id: 'p1' },
      { op: 'delay', ms: 60 },
      { op: 'delta', id: 'A', text: 'Second' },
      { op: 'result', id: 'A', status: 'succeeded' },
      { op: 'repeat' },
      { op: 'exit', code: 0 },
    ]);
    processes.push(a);
    const b = await start(box, second, [
      { op: 'receive', type: 'user', id: 'X' }, { op: 'exit', code: 17 },
    ]);
    processes.push(b);
    assert.notEqual(a.child.pid, b.child.pid);
    for (const [proc, cwd] of [[a, first], [b, second]]) {
      assert.deepEqual(await proc.read(), {
        type: 'ready', pid: proc.child.pid, cwd, home: box.home, temp: box.temp,
      });
    }
    a.child.stdin.write(JSON.stringify(prompt) + '\n');
    assert.deepEqual(await a.read(), { type: 'delta', id: 'A', text: 'First' });
    assert.deepEqual(await a.read(), { type: 'question', id: 'q1', text: 'Which viewport?' });
    b.child.stdin.end(JSON.stringify(other) + '\n');
    assert.deepEqual(await b.closed, [17, null]);
    assert.equal(a.child.exitCode, null);
    await a.verifyTrace([prompt]);
    a.child.stdin.write(JSON.stringify(answer) + '\n');
    assert.deepEqual(await a.read(), { type: 'permission', id: 'p1', text: 'Read navigation?' });
    await a.verifyTrace([prompt, answer]);
    const before = performance.now();
    a.child.stdin.end(JSON.stringify(grant) + '\n');
    assert.deepEqual(await a.read(), { type: 'delta', id: 'A', text: 'Second' });
    assert.ok(performance.now() - before >= 50, 'delay must precede the second fragment');
    const result = { type: 'result', id: 'A', status: 'succeeded' };
    assert.deepEqual(await a.read(), result);
    assert.deepEqual(await a.read(), result);
    assert.deepEqual(await a.closed, [0, null]);
    assert.equal(a.errors() + b.errors(), '');
    for (const [proc, expected] of [[a, [prompt, answer, grant]], [b, [other]]]) {
      const records = await proc.verifyTrace(expected);
      t.diagnostic(`verified frames: ${records.length}`);
    }
  } finally {
    await Promise.all(processes.map(proc => proc.dispose()));
    await box.dispose();
  }
  await assert.rejects(stat(box.root), { code: 'ENOENT' });
});

test('website commands have distinct exit codes; changes do not leak into the second project', async () => {
  const box = await createSandbox();
  try {
    const [first, second] = box.projects;
    const original = await readFile(join(second, 'index.html'), 'utf8');
    await appendFile(join(first, 'index.html'), '<!-- local edit -->');
    assert.equal(await readFile(join(second, 'index.html'), 'utf8'), original);
    for (const [cwd, mode, code] of [[first, 'pass', 0], [second, 'fail', 1]]) {
      const check = spawnSync(process.execPath, ['check.mjs', mode], {
        cwd, env: box.env, encoding: 'utf8', timeout: 5000,
      });
      assert.equal(check.status, code, check.stderr);
      assert.match(code ? check.stderr : check.stdout, code ? /^FAIL:/ : /^PASS:/);
    }
    await assert.rejects(box.prepareCli(process.cwd(), []), /sandbox project/);
  } finally {
    await box.dispose();
  }
});
