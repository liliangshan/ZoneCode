import assert from 'node:assert/strict';
import { spawn, spawnSync } from 'node:child_process';
import { randomUUID } from 'node:crypto';
import { once } from 'node:events';
import { join } from 'node:path';
import { createInterface } from 'node:readline';
import { createSandbox } from './sandbox.mjs';
import { openModelSink } from './model-sink.mjs';

/** Bound a single protocol exchange, clearing the timeout even if the child exits early. */
async function within(promise, description) {
  let timer;
  try {
    return await Promise.race([promise, new Promise((_, reject) => {
      timer = setTimeout(() => reject(new Error(`Timed out: ${description}`)), 15000);
    })]);
  } finally {
    clearTimeout(timer);
  }
}

/** Create an opt-in CLI test environment. Only the two private sinks provide model responses. */
export async function createCliProbe(t) {
  const box = await createSandbox();
  const cwd = box.projects[0];
  const binary = process.env.ZONECODE_TEST_CLI || 'claude';
  const env = {
    ...box.env, PATH: process.env.PATH, CLAUDE_CONFIG_DIR: join(box.home, '.claude'),
    CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC: '1', DISABLE_AUTOUPDATER: '1',
    ANTHROPIC_API_KEY: 'offline-test-placeholder',
  };
  const sinks = [];
  const children = new Set();
  let peak = 0;
  t.after(async () => {
    for (const child of children) child.kill('SIGKILL');
    await Promise.allSettled([...children].map(child => child.closed));
    await Promise.all(sinks.map(sink => sink.close()));
    await box.dispose();
  });
  const version = spawnSync(binary, ['--version'], { cwd, env, encoding: 'utf8', timeout: 10000 });
  assert.equal(version.status, 0, `Install a compatible Claude Code CLI or set ZONECODE_TEST_CLI: ${version.error?.message ?? version.status}`);
  t.diagnostic(`${version.stdout.trim()} · ${process.platform}/${process.arch} · both areas use first/website`);

  /** One persistent stdin/stdout pair. A replacement is forbidden until the old PID has closed. */
  function launch(area, resume) {
    assert.ok(children.size < 2, 'would start a third persistent CLI');
    const child = spawn(binary, [
      '--bare', '--print', '--verbose', '--input-format', 'stream-json', '--output-format', 'stream-json',
      '--setting-sources', '', '--strict-mcp-config', '--tools', '', '--disable-slash-commands',
      '--system-prompt', 'Offline fixture', '--model', area.models.normal,
      resume ? '--resume' : '--session-id', area.sessionId,
    ], { cwd, env: { ...env, ANTHROPIC_BASE_URL: area.sink.url }, windowsHide: true });
    children.add(child);
    peak = Math.max(peak, children.size);
    child.closed = once(child, 'close');
    child.once('close', () => children.delete(child));
    child.stderr.resume();
    const lines = createInterface({ input: child.stdout, crlfDelay: Infinity });
    const reader = lines[Symbol.asyncIterator]();
    const pending = [];
    let initialized = false;
    t.diagnostic(`${area.name} ${resume ? 'resume' : 'start'} pid=${child.pid} session=${area.sessionId.slice(0, 8)}`);

    /** Keep out-of-order results until their matching control ACK or terminal event is requested. */
    async function read(match) {
      for (;;) {
        const index = pending.findIndex(match);
        if (index !== -1) return pending.splice(index, 1)[0];
        const line = await reader.next();
        assert.ok(!line.done, `${area.name} closed its output before the expected event`);
        const frame = JSON.parse(line.value);
        if (frame.type === 'system' && frame.subtype === 'init') {
          assert.equal(frame.cwd, cwd);
          assert.equal(frame.session_id, area.sessionId);
          initialized = true;
        } else if (frame.type === 'control_response' || frame.type === 'result') {
          pending.push(frame);
        }
      }
    }

    /** Write exactly one stream-json input, never a shell command. */
    function write(frame) {
      assert.ok(children.has(child) && child.stdin.writable);
      child.stdin.write(`${JSON.stringify(frame)}\n`);
    }

    return {
      pid: child.pid,
      write,
      /** Ensure the ACK is for this request, not another command from the same area. */
      async control(request) {
        const id = randomUUID();
        write({ type: 'control_request', request_id: id, request });
        const frame = await within(read(e => e.type === 'control_response' && e.response.request_id === id), request.subtype);
        assert.equal(frame.response.subtype, 'success',
          `${area.name}: ${request.subtype} rejected: ${String(frame.response.error ?? 'no detail').slice(0, 250)}`);
      },
      /** A control response or closed HTTP stream alone is not a terminal result. */
      async result() {
        const frame = await within(read(e => e.type === 'result'), `${area.name} result`);
        assert.ok(initialized);
        assert.equal(frame.session_id, area.sessionId);
        return frame;
      },
      /** Close stdin and wait for the process to actually exit before reopening this session. */
      async close() {
        child.stdin.end();
        const [code, signal] = await within(child.closed, `${area.name} exit`);
        assert.equal(signal, null);
        return code;
      },
    };
  }

  /** Start one area in the shared project. Both areas also share a single temporary CLI profile. */
  async function openArea(name, normal, taskFlow) {
    const sink = await openModelSink();
    sinks.push(sink);
    const area = { name, models: { normal, taskFlow }, sessionId: randomUUID(), sink };
    let cli = launch(area, false);
    let selected = normal;
    let active;
    let restartPending = false;
    const turns = [];
    return {
      sessionId: area.sessionId,
      /** Snapshot physical identity, distinct from the persistent context identifier. */
      get pid() { return cli.pid; },
      /** Expose the observed requests for cross-area and duplicate-delivery assertions. */
      get requests() { return sink.requests; },
      /** Expose CLI-generated validation probes separately from actual turns. */
      get modelChecks() { return sink.modelChecks; },
      /** Stage an edit without sending a control frame into a running turn. */
      select(route, model, requiresRestart = false) {
        assert.ok(Object.hasOwn(area.models, route));
        area.models[route] = model;
        restartPending ||= requiresRestart;
        return restartPending ? 'after-idle-restart' : 'next-request';
      },
      /** Exercise the fallback for versions/configurations that cannot switch in place. */
      async restartIfIdle() {
        if (active || !restartPending) return false;
        assert.equal(await cli.close(), 0);
        cli = launch(area, true);
        selected = area.models.normal;
        restartPending = false;
        return true;
      },
      /** Switch routes on the same CLI and verify the actual outbound model, history and input. */
      async begin(tag, route = 'normal') {
        assert.ok(!active && !restartPending, 'area is not ready for another turn');
        const target = { pid: cli.pid, executionId: randomUUID(), tag };
        active = target;
        const model = area.models[route];
        assert.ok(model);
        if (model !== selected) {
          await cli.control({ subtype: 'set_model', model });
          selected = model;
        }
        const request = sink.next();
        const text = `fixture:${name}:${tag}`;
        cli.write({ type: 'user', message: { role: 'user', content: [{ type: 'text', text }] } });
        target.request = await request;
        const { dialogue } = target.request;
        assert.equal(target.request.model, model);
        assert.ok(dialogue.at(-1).text.endsWith(text));
        const other = name === 'main' ? 'parallel' : 'main';
        assert.ok(!dialogue.some(row => row.text.includes(`fixture:${other}:`)), 'foreign history');
        for (const previous of turns) {
          assert.equal(dialogue.filter(row => row.role === 'user' && row.text.includes(previous.prompt)).length, 1);
          assert.equal(dialogue.filter(row => row.role === 'assistant' && row.text === previous.reply).length, 1);
        }
        t.diagnostic(`${name} pid=${cli.pid} ${tag} ${route} → ${model}; verified history=${turns.length}`);
        return target;
      },
      /** Confirm that a held response still completes under the original turn and session. */
      async finish(target) {
        assert.equal(active, target);
        const reply = `reply-fixture:${name}:${target.tag}`;
        target.request.reply(reply);
        const result = await cli.result();
        assert.equal(result.is_error, false);
        assert.equal(result.result, reply);
        turns.push({ prompt: `fixture:${name}:${target.tag}`, reply });
        active = undefined;
      },
      /** Only interrupt the original area generation and turn. Observe ACK, stream close and result. */
      async stop(target) {
        if (!active || target.pid !== cli.pid || active.executionId !== target.executionId) return false;
        await cli.control({ subtype: 'interrupt' });
        await within(active.request.closed, 'interrupted model stream');
        const result = await cli.result();
        assert.equal(result.is_error, true);
        assert.equal(result.subtype, 'error_during_execution');
        t.diagnostic(`${name} pid=${cli.pid} ${target.tag} interrupt: ACK + stream closed + ${result.subtype}`);
        active = undefined;
        return true;
      },
      /** Shut down the test instance without restarting it. */
      async close() {
        assert.ok(!active);
        return cli.close();
      },
    };
  }
  return { openArea, processCounts: () => ({ live: children.size, peak }) };
}
