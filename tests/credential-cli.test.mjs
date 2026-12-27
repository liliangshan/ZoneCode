// C0 contract probe only. Real CLI and pipes; disposable model, API, form and credential host.
import assert from 'node:assert/strict';
import { randomUUID } from 'node:crypto';
import { readdir, readFile } from 'node:fs/promises';
import { createServer } from 'node:http';
import { join } from 'node:path';
import { test } from 'node:test';
import { setTimeout as delay } from 'node:timers/promises';
import { openCli, results, text, textOf, uses } from './fixtures/mcp-cli.mjs';

const serverName = 'llsccaiHttp';
const prefix = `mcp__${serverName}__`;
const cli = process.env.ZONECODE_TEST_CLI;
const hold = Number(process.env.ZONECODE_TEST_FORM_MS ?? 65000);
const options = { skip: cli ? false : 'Requires ZONECODE_TEST_CLI', timeout: 45000 };
const calls = (s, kind) => s.log.filter(item => item.kind === kind);
const plan = (name, input) => ({ name: prefix + name, input, id: `toolu_${randomUUID().replaceAll('-', '')}` });
const tools = ['credential_create', 'http_fetch'].map(name => ({
  name, description: 'Disposable credential contract probe',
  inputSchema: { type: 'object', additionalProperties: false, properties: Object.fromEntries(
    (name === 'credential_create' ? ['id', 'reference'] : ['url', 'credential']).map(field => [field, { type: 'string' }])) },
}));
const done = [{ text: 'complete' }];

// Examine all request bytes and both pipe directions. Never include a raw frame or marker in failures.
function audit(markers) {
  const seen = { model: 0, stdin: 0, stdout: 0, users: 0 };
  const exposures = new Set();
  const scan = (where, data) => {
    if (markers.some(m => data.includes(m) || data.includes(Buffer.from(m).toString('base64')))) exposures.add(where);
  };
  return {
    inspect(where, line) {
      seen[where]++;
      if (where === 'stdin' && JSON.parse(line).type === 'user') seen.users++;
      scan(where, line);
    },
    async finish(t, s, expected, userTurns = 1) {
      await s.finish(); // Let the CLI flush its session and close the pipes before examining the files.
      const dir = join(s.saved.root, 'home');
      let count = 0, transcript = false;
      async function walk(path) {
        for (const f of await readdir(path, { withFileTypes: true })) {
          const child = join(path, f.name);
          if (f.isDirectory()) await walk(child);
          if (!f.isFile()) continue;
          const data = await readFile(child);
          count++;
          scan('profile', data);
          if (f.name === `${s.saved.session}.jsonl` && data.includes(expected)) transcript = true;
        }
      }
      await walk(dir);
      assert.ok(transcript, 'missing original session transcript or expected tool evidence');
      assert.ok(seen.model >= s.requests.length && seen.stdin && seen.stdout);
      assert.equal(seen.users, userTurns, 'unexpected additional user submission');
      assert.equal(exposures.size, 0, 'synthetic value escaped to a monitored channel');
      t.diagnostic(`model turns=${s.requests.length}, HTTP to model=${seen.model}, pipe frames=${seen.stdin}/${seen.stdout}, profile files=${count}, marker hits=0`);
    },
  };
}

// Nothing supplied by the model determines where a value goes. Only the two fixed local routes exist.
async function apiFixture(t, login, token) {
  const hits = [];
  const api = createServer((req, res) => {
    hits.push(req.url);
    const valid = req.method === 'POST' && req.url === '/login' && req.headers.authorization === login;
    if (valid) return res.writeHead(200, { 'content-type': 'application/json' }).end(JSON.stringify({ access_token: token }));
    if (req.method === 'GET' && req.url === '/orders' && req.headers.authorization === token) return res.end('ok');
    res.writeHead(400).end();
  });
  await new Promise(resolve => api.listen(0, '127.0.0.1', resolve));
  t.after(() => { api.closeAllConnections(); api.close(); });
  const base = `http://127.0.0.1:${api.address().port}`;
  return { hits, base, async send(path, value) {
    assert.ok(path === '/login' || path === '/orders');
    const r = await fetch(base + path, { method: path === '/login' ? 'POST' : 'GET', redirect: 'error',
      headers: { authorization: value }, signal: AbortSignal.timeout(5000) });
    assert.equal(r.status, 200, 'expected the unmodified synthetic value');
    return r;
  } };
}

test('C0-01 | held SDK call resumes once, exchanges only a reference and sends exact raw values',
  { ...options, timeout: hold + 60000 }, async t => {
    assert.ok(Number.isSafeInteger(hold) && hold > 0 && hold <= 600000);
    const secret = randomUUID(), token = randomUUID();
    const check = audit([secret, token]);
    const api = await apiFixture(t, secret, token);
    const first = plan('credential_create', { id: 'login' });
    const login = plan('http_fetch', { url: api.base + '/login', credential: 'login' });
    const orders = plan('http_fetch', { url: api.base + '/orders', credential: 'session' });
    const form = Promise.withResolvers(), approved = Promise.withResolvers();
    const values = new Map(), refs = new Map(), claimed = new Set();
    let redeem, heldMs, settled = false, duplicate = 0, formOpened = false;
    const planned = [first, login];
    // The mock host records the control write *after* the real callback becomes observable.
    // The CLI itself sees the allow frame immediately. No grant is inferred from call arrival.
    async function dispatch(entry) {
      const { toolUseId: id, input } = entry;
      const expected = planned.find(p => p.id === id);
      assert.ok(expected && expected.name === prefix + entry.name && JSON.stringify(expected.input) === JSON.stringify(input));
      if (claimed.has(id)) { duplicate++; return text('already handled'); }
      claimed.add(id);
      if (id === first.id) {
        await approved.promise;
        formOpened = true;
        const start = performance.now();
        values.set('login', await form.promise);
        heldMs = performance.now() - start;
        return text('saved:login');
      }
      if (id === login.id) {
        const body = await (await api.send('/login', values.get('login'))).json();
        const ref = randomUUID();
        refs.set(ref, body.access_token);
        return text(JSON.stringify({ reference: ref }));
      }
      if (id === redeem?.id) {
        assert.ok(refs.has(input.reference), 'unknown or stale candidate');
        values.set(input.id, refs.get(input.reference));
        refs.delete(input.reference);
        return text('saved:session');
      }
      assert.equal(id, orders.id);
      const r = await api.send('/orders', values.get('session'));
      return text(await r.text());
    }
    const s = await openCli(t, { serverName, tools, fullAccess: false, inspect: check.inspect, turnTimeout: hold + 35000,
      onPermission: entry => {
        assert.ok(planned.some(p => p.id === entry.toolUseId && p.name === entry.name));
        return true;
      },
      onCall: dispatch,
      reply(n, body) {
        if (n === 2) {
          const { reference } = JSON.parse(textOf(results(body).at(-1)));
          redeem = plan('credential_create', { id: 'session', reference });
          planned.push(redeem, orders);
        }
        return planned[n] ? [planned[n]] : done;
      },
    });
    const turn = s.turn('Try the two local routes').finally(() => { settled = true; });
    await s.until(() => calls(s, 'call').length === 1, 'original form call');
    const early = performance.now();
    assert.equal(calls(s, 'permission')[0]?.toolUseId, first.id);
    assert.equal(values.size + api.hits.length, 0);
    const replay = await dispatch(structuredClone(calls(s, 'call')[0]));
    assert.equal(replay.content[0].text, 'already handled');
    assert.equal(values.size + api.hits.length, 0);
    assert.equal(formOpened, false, 'a received callback alone is not a recorded approval');
    approved.resolve();
    await Promise.resolve();
    assert.equal(formOpened, true);
    const observation = new AbortController();
    try {
      await Promise.race([delay(hold, undefined, { signal: observation.signal }), turn]);
      assert.ok(!settled && s.requests.length === 1 && !calls(s, 'notifications/cancelled').length,
        `SDK stopped waiting at ${Math.round(performance.now() - early)}ms`);
      assert.equal(api.hits.length, 0);
    } finally { observation.abort(); form.resolve(secret); }
    const terminal = await turn;
    assert.ok(terminal.subtype === 'success' && terminal.session_id === s.saved.session);
    assert.ok(heldMs >= hold - 5);
    assert.equal(s.requests.length, 5);
    assert.equal(calls(s, 'permission').length, 4);
    assert.equal(calls(s, 'call').length, 4);
    const beforeReplay = api.hits.length;
    const sent = calls(s, 'call').find(entry => entry.toolUseId === login.id);
    const repeated = await dispatch(structuredClone(sent));
    assert.equal(repeated.content[0].text, 'already handled');
    assert.equal(api.hits.length, beforeReplay);
    assert.equal(duplicate, 2);
    assert.equal(refs.size, 0);
    assert.deepEqual(api.hits, ['/login', '/orders']);
    assert.deepEqual(uses(s.requests.at(-1)).map(p => p.id), planned.map(p => p.id));
    assert.deepEqual(results(s.requests.at(-1)).map(p => p.tool_use_id), planned.map(p => p.id));
    assert.ok(results(s.requests.at(-1)).every(p => !p.is_error));
    assert.equal(textOf(results(s.requests.at(-1)).at(-1)), 'ok');
    t.diagnostic(`held=${Math.round(heldMs)}ms, user turns=1, approvals=4, callbacks=4, early=1, injected duplicate=${duplicate}, API=1+1`);
    await check.finish(t, s, orders.id);
  });

test('C0-01 | interrupt cancels the waiting RPC; late save cannot cross into a new turn', options, async t => {
  const secret = randomUUID(), token = randomUUID();
  const check = audit([secret, token]);
  const api = await apiFixture(t, secret, token);
  const first = plan('credential_create', { id: 'first' });
  const form = Promise.withResolvers();
  const s = await openCli(t, { serverName, tools, inspect: check.inspect, fullAccess: false,
    reply: n => n === 0 ? [first] : done,
    onCall: () => form.promise,
  });
  const start = s.turn('Request a local form');
  await s.until(() => calls(s, 'call').length === 1, 'waiting form');
  const [call] = calls(s, 'call');
  assert.equal(call.toolUseId, first.id);
  const before = performance.now();
  await s.control({ subtype: 'interrupt' });
  await start;
  await s.until(() => calls(s, 'notifications/cancelled').length === 1, 'RPC cancellation');
  const elapsed = Math.round(performance.now() - before);
  assert.equal(calls(s, 'notifications/cancelled')[0].params.requestId, call.rpcId);
  assert.equal(s.requests.length, 1);
  // Return an obsolete, non-secret receipt before submitting a distinct user frame on the same pipe.
  const late = `obsolete-${randomUUID()}`;
  form.resolve(text(late));
  await form.promise;
  const next = await s.turn('Next independent turn');
  assert.ok(next.subtype === 'success' && next.session_id === s.saved.session);
  assert.ok(!JSON.stringify(s.requests).includes(late));
  assert.equal(s.requests.length, 2);
  assert.equal(calls(s, 'call').length, 1);
  assert.equal(calls(s, 'returned').length, 1);
  assert.equal(results(s.requests.at(-1)).filter(r => r.tool_use_id === first.id && r.is_error).length, 1);
  assert.equal(api.hits.length, 0);
  t.diagnostic(`cancelled after interrupt=${elapsed}ms, RPC matched, next turn had no obsolete receipt, API=0`);
  await check.finish(t, s, first.id, 2);
});

test('C0-01 | denying the original permission never starts an SDK call', options, async t => {
  const secret = randomUUID(), token = randomUUID();
  const check = audit([secret, token]);
  const api = await apiFixture(t, secret, token);
  const login = plan('http_fetch', { url: api.base + '/login', credential: 'login' });
  const approval = Promise.withResolvers();
  const s = await openCli(t, { serverName, tools, inspect: check.inspect, fullAccess: false,
    reply: n => n === 0 ? [login] : done,
    onPermission: () => approval.promise,
    onCall: () => text('unexpected'),
  });
  const turn = s.turn('Check permission');
  await s.until(() => calls(s, 'permission').length === 1, 'permission request');
  assert.equal(calls(s, 'permission')[0].toolUseId, login.id);
  assert.equal(calls(s, 'call').length, 0);
  approval.resolve(false);
  await turn;
  assert.equal(calls(s, 'call').length, 0);
  assert.equal(s.requests.length, 2);
  assert.equal(results(s.requests.at(-1)).filter(r => r.tool_use_id === login.id && r.is_error).length, 1);
  assert.equal(api.hits.length, 0);
  t.diagnostic('permissions=1, calls=0, API=0');
  await check.finish(t, s, login.id);
});

for (const reason of ['expired', 'cancelled']) {
  test(`C0-01 | form ${reason} settles the same tool once, without a new user input`, options, async t => {
    const secret = randomUUID(), token = randomUUID();
    const check = audit([secret, token]);
    const api = await apiFixture(t, secret, token);
    const first = plan('credential_create', { id: 'local' });
    const form = Promise.withResolvers();
    let closed = false;
    function resolve(status) {
      if (closed) return false;
      closed = true;
      form.resolve(text(status));
      return true;
    }
    const s = await openCli(t, { serverName, tools, inspect: check.inspect,
      reply: n => n === 0 ? [first] : done,
      onCall() { return form.promise; },
    });
    const turn = s.turn('Request a local form');
    await s.until(() => calls(s, 'call').length === 1, 'pending form');
    if (reason === 'expired') await delay(100); // Accelerated host deadline, not the CLI timeout.
    assert.ok(resolve(reason));
    assert.equal(resolve('saved'), false);
    const result = await turn;
    assert.ok(result.subtype === 'success' && result.session_id === s.saved.session);
    assert.equal(calls(s, 'permission').length, 0);
    assert.equal(calls(s, 'call').length, 1);
    assert.equal(s.requests.length, 2);
    const receipt = results(s.requests[1]);
    assert.equal(receipt.length, 1);
    assert.equal(receipt[0].tool_use_id, first.id);
    assert.ok(textOf(receipt[0]) === reason);
    assert.equal(api.hits.length, 0);
    t.diagnostic(`form=${reason}, receipts=1, API=0`);
    await check.finish(t, s, first.id);
  });
}
