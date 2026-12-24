// Behaviour of the real CLI that the third-party MCP bridge relies on. Opt-in: run it before changing the pinned CLI.
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { isAbsolute } from 'node:path';
import { test } from 'node:test';
import { setTimeout as sleep } from 'node:timers/promises';
import { PREFIX, call, openCli, results, text, textOf, uses } from './fixtures/mcp-cli.mjs';

const cli = process.env.ZONECODE_TEST_CLI;
const options = { concurrency: 4, timeout: 90000, skip: cli ? false : 'Set ZONECODE_TEST_CLI to an absolute CLI path' };
const tool = (name, extra = {}) => ({ name, description: `Tool ${name}`, inputSchema: { type: 'object', properties: {} }, ...extra });
const once = (...blocks) => n => n === 0 ? blocks : [{ text: 'done' }];
const only = (log, kind) => log.filter(entry => entry.kind === kind);

test('CLI contract for the SDK MCP bridge', options, async t => {
  assert.ok(isAbsolute(cli), 'ZONECODE_TEST_CLI must be absolute');
  const version = spawnSync(cli, ['--version'], { env: { PATH: '/usr/bin:/bin', HOME: '/var/empty' }, encoding: 'utf8', timeout: 20000 });
  assert.equal(version.status, 0);
  t.diagnostic(`${version.stdout.trim()} · ${process.platform}/${process.arch}`);
  const cases = [];
  const check = (name, run) => cases.push(t.test(name, run));

  for (const fullAccess of [false, true]) check(`call ID, full access ${fullAccess}`, async t => {
    const planned = call('db__read', { table: 'notes' });
    const s = await openCli(t, { fullAccess, tools: [tool('db__read')], reply: once(planned), onCall: () => text('ok') });
    await s.turn('go');
    const [callback, ...rest] = only(s.log, 'call');
    assert.equal(rest.length, 0);
    assert.equal(callback.toolUseId, planned.id);
    assert.deepEqual(callback.input, planned.input);
    // Only restricted access asks. The host has to answer; no tool is preauthorized.
    assert.deepEqual(only(s.log, 'permission').map(p => [p.name, p.toolUseId]), fullAccess ? [] : [[planned.name, planned.id]]);
    assert.equal(results(s.requests[1])[0].tool_use_id, planned.id);
  });

  check('list_changed refreshes the next turn without a restart', async t => {
    const names = body => body.tools.filter(x => x.name.startsWith(PREFIX)).map(x => x.name.slice(PREFIX.length));
    const s = await openCli(t, { tools: [tool('a__one', { description: 'D'.repeat(6000) }), tool('b__two')], onCall: () => text('never'),
      reply: n => n === 2 ? [call('a__one')] : [{ text: 'ok' }] });
    await s.turn('first');
    assert.deepEqual(names(s.requests[0]), ['a__one', 'b__two']);
    // Long descriptions are cut at registration, so the relay must write the full text back.
    const length = s.requests[0].tools.find(x => x.name === `${PREFIX}a__one`).description.length;
    assert.ok(length < 6000, `description was not truncated: ${length}`);
    t.diagnostic(`description limit ${length}`);
    s.state.tools = [tool('b__two'), tool('c__three')];
    const lists = only(s.log, 'list').length;
    await s.notify('notifications/tools/list_changed');
    await s.until(() => only(s.log, 'list').length > lists, 'tools/list after list_changed');
    await sleep(200);
    await s.turn('second');
    // A removed tool is still offered to the model, but the CLI refuses to call it. The relay must filter it out.
    assert.deepEqual(names(s.requests.at(-1)), ['a__one', 'b__two', 'c__three']);
    assert.match(JSON.stringify(s.requests.at(-1).messages), /first/);
    await s.turn('call the removed tool');
    const [refused] = results(s.requests.at(-1));
    assert.equal(refused.is_error, true);
    assert.match(textOf(refused), /No such tool/);
    assert.equal(only(s.log, 'call').length, 0);
  });

  check('stringified arguments are coerced by schema before the callback', async t => {
    const inputSchema = { type: 'object', required: ['filter'], properties: { filter: { type: 'object' }, ids: { type: 'array', items: { type: 'integer' } },
      limit: { type: 'integer' }, exact: { type: 'boolean' }, note: { type: 'string' } } };
    const sent = { filter: '{"a":1}', ids: '[1,2]', limit: '5', exact: 'true', note: '7' };
    const s = await openCli(t, { fullAccess: false, tools: [tool('db__find', { inputSchema })], reply: once(call('db__find', sent)), onCall: () => text('ok') });
    await s.turn('go');
    const expected = { filter: { a: 1 }, ids: [1, 2], limit: 5, exact: true, note: '7' };
    assert.deepEqual(only(s.log, 'call')[0].input, expected);
    assert.deepEqual(only(s.log, 'permission')[0].input, expected);
    t.diagnostic(`history input: ${JSON.stringify(uses(s.requests[1])[0].input)}`);
  });

  // The Rust side repeats this conversion to compare calls, so both read the same table.
  check('argument conversion matches the shared table', async t => {
    const { $defs, cases } = JSON.parse(readFileSync(new URL('./fixtures/mcp-coercion.json', import.meta.url), 'utf8'));
    const rows = cases.map(({ schema, change, keep }, i) => {
      const pairs = [...change, ...keep.map(value => [value, value])];
      const fields = pick => Object.fromEntries(pairs.map((pair, j) => [`p${j}`, pick(pair)]));
      return { name: `c__${i}`, sent: fields(p => p[0]), expected: fields(p => p[1]),
        tool: tool(`c__${i}`, { inputSchema: { type: 'object', properties: fields(() => schema), $defs } }) };
    });
    const s = await openCli(t, { tools: rows.map(row => row.tool), onCall: () => text('ok'),
      reply: n => n < rows.length ? [call(rows[n].name, rows[n].sent)] : [{ text: 'done' }] });
    await s.turn('go');
    const calls = only(s.log, 'call');
    assert.equal(calls.length, rows.length);
    rows.forEach((row, i) => assert.deepEqual(calls[i].input, row.expected, JSON.stringify(cases[i].schema)));
  });

  check('structuredContent replaces the text shown to the model', async t => {
    const s = await openCli(t, { tools: [tool('db__read')], reply: once(call('db__read')),
      onCall: () => ({ ...text('VISIBLE-TEXT'), structuredContent: { key: 'STRUCTURED' } }) });
    await s.turn('go');
    const seen = JSON.stringify(results(s.requests[1])[0]);
    assert.match(seen, /STRUCTURED/);
    assert.doesNotMatch(seen, /VISIBLE-TEXT/);
  });

  const large = { _meta: { 'anthropic/maxResultSizeChars': 300000 } };
  for (const [label, unit, size, inline, extra] of [['ASCII', 'row, ', 50000, true], ['ASCII', 'row, ', 50001, false],
    ['Chinese', '中文结果，', 50000, true], ['Chinese', '中文结果，', 50001, false], ['ASCII with _meta', 'row, ', 262144, true, large]]) {
    check(`${size} characters of ${label}: ${inline ? 'inline' : 'preview only'}`, async t => {
      const body = unit.repeat(Math.ceil(size / unit.length)).slice(0, size);
      const s = await openCli(t, { tools: [tool('db__read', extra)], reply: once(call('db__read')), onCall: () => text(body) });
      await s.turn('go');
      const seen = textOf(results(s.requests[1])[0]);
      if (inline) assert.equal(seen, body);
      else assert.ok(seen.length < 5000 && seen.includes('persisted-output'), `unexpected ${seen.length} characters`);
    });
  }

  check('stop cancels by RPC ID, records a rejection and drops the late result', async t => {
    let release;
    const held = new Promise(resolve => { release = resolve; });
    const s = await openCli(t, { tools: [tool('db__write')], reply: once(call('db__write')), onCall: () => held });
    const first = s.turn('first');
    await s.until(() => only(s.log, 'call').length === 1, 'tools/call');
    await s.control({ subtype: 'interrupt' });
    await first;
    const [cancelled] = only(s.log, 'notifications/cancelled');
    assert.equal(cancelled.params.requestId, only(s.log, 'call')[0].rpcId);
    release(text('LATE-RESULT'));
    await sleep(300);
    await s.turn('second');
    const history = s.requests.at(-1);
    assert.doesNotMatch(JSON.stringify(history), /LATE-RESULT/);
    // The model is told the call was rejected even though it may already have run.
    assert.match(textOf(results(history)[0]), /reject/i);
    assert.equal(only(s.log, 'call').length, 1);
  });

  check('a crash keeps the call in history under its ID, with a result of the CLI\'s own', async t => {
    const planned = call('db__write');
    const tools = [tool('db__write')];
    const first = await openCli(t, { tools, reply: once(planned), onCall: () => new Promise(() => {}) });
    void first.turn('first').catch(() => {});
    await first.until(() => only(first.log, 'call').length === 1, 'tools/call');
    await sleep(500); // The CLI writes its history shortly after the call starts.
    await first.crash();
    const s = await openCli(t, { resume: first.saved, tools, reply: () => [{ text: 'done' }], onCall: () => text('never') });
    await s.turn('second');
    const history = s.requests.at(-1);
    // The relay finds a lost call by exactly these two facts after a restart.
    assert.deepEqual(uses(history).map(part => [part.id, part.name]), [[planned.id, planned.name]]);
    assert.deepEqual(results(history).map(part => [part.tool_use_id, part.is_error]), [[planned.id, true]]);
    assert.equal(only(s.log, 'call').length, 0);
  });

  for (const readOnly of [false, true]) check(`two calls in one answer, readOnlyHint ${readOnly}`, async t => {
    const tools = ['a__x', 'b__y'].map(name => tool(name, { annotations: { readOnlyHint: readOnly } }));
    const s = await openCli(t, { tools, reply: once(call('a__x'), call('b__y')), onCall: async ({ name }) => { await sleep(400); return text(name); } });
    await s.turn('go');
    const order = s.log.filter(e => ['call', 'returned'].includes(e.kind)).map(e => e.kind);
    assert.deepEqual(order, readOnly ? ['call', 'call', 'returned', 'returned'] : ['call', 'returned', 'call', 'returned']);
    assert.deepEqual(results(s.requests[1]).map(textOf), ['a__x', 'b__y']);
  });

  check('an unknown tool name returns an error and the turn continues', async t => {
    const s = await openCli(t, { tools: [tool('db__read')], reply: once(call('db__gone')), onCall: () => text('never') });
    assert.equal((await s.turn('go')).subtype, 'success');
    const [failure] = results(s.requests[1]);
    assert.equal(failure.is_error, true);
    assert.match(textOf(failure), /No such tool/);
    assert.equal(only(s.log, 'call').length, 0);
  });
  await Promise.all(cases);
});
