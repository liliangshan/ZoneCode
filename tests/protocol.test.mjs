import assert from 'node:assert/strict';
import { test } from 'node:test';
import { appendFile, readFile } from 'node:fs/promises';
import { join } from 'node:path';
import { createSandbox } from './fixtures/sandbox.mjs';
import { mockIPC, clearMocks } from '@tauri-apps/api/mocks';
import { tauriAdapter } from '../src/bridge/tauri.ts';
import { protocol, decode, UPDATE } from '../packages/chat-protocol/index.ts';
import data from '../packages/chat-protocol/samples.json' with { type: 'json' };

const { messages: m, routes } = data;

/** Build the same complete envelope as the Rust fixture. */
function frame(key, direction = 'event', route = routes.A, seq = 1) {
  const packet = { route, message: structuredClone(m[key]) };
  if (direction === 'event') packet.seq = seq;
  if (key === 'stop' || key === 'running') packet.executionId = 'run-1';
  return packet;
}

/** Drive one ordered subscription; the renderer is deliberately not a queue owner. */
function view(route = routes.A) {
  const delivered = [];
  const port = protocol(route, value => delivered.push(value));
  let seq = 0;
  /** Emit a host frame with either a snapshot revision or an ordinary incremental event. */
  function emit(key, initial, changes = {}) {
    const packet = frame(key, 'event', route, ++seq);
    if (initial !== undefined) packet.initial = initial;
    Object.assign(packet.message, changes);
    port.receive(packet);
    return packet;
  }
  return { ...port, delivered, emit, init: () => data.initial.forEach(k => emit(k, 9)) };
}

test('shared contract: original requests and events round-trip; rejected envelopes agree with Rust', () => {
  for (const group of ['initial', 'events', 'requests']) {
    const direction = group === 'requests' ? 'request' : 'event';
    for (const key of data[group]) {
      const f = frame(key, direction);
      if (group === 'initial') f.initial = 9;
      assert.deepEqual(decode(f, direction, routes.A).message, m[key]);
    }
  }
  for (const [key, direction, route, changes, expected] of data.reject) {
    const f = frame(key, direction, routes[route]);
    Object.assign(f.message, changes);
    assert.throws(() => decode(f, direction, routes.A), { message: expected }, key);
  }
});

test('init is atomic; interleaved append and patches arrive before the terminal state', () => {
  const v = view();
  v.emit('history', 9);
  v.emit('append');
  v.emit('patch');
  v.emit('language', 9);
  v.emit('models', 9);
  v.emit('running', 9);
  assert.equal(v.delivered.length, 0);
  assert.throws(() => v.request(m.submit), /QUEUE_CONFLICT/);
  assert.throws(() => v.emit('queue', 10), /INCONSISTENT_SNAPSHOT/);
  v.emit('queue', 9);
  const last = v.emit('final');
  v.emit('idle');
  v.receive(last);
  assert.deepEqual(v.delivered, [m.language, m.history, m.models, m.queue, m.running, m.append, m.patch, m.final, m.idle]);
  assert.equal(last.message.segments[0].text, '已完成');
  assert.throws(() => v.request(m.stop), /STALE_EXECUTION/);
  v.emit('empty');
  assert.throws(() => v.request(m.submit), /QUEUE_CONFLICT/);
});

test('A → B → A: delayed delivery cannot settle a new submission, even with identical body ids', () => {
  for (const route of [routes.B, routes.A2]) {
    const v = view(route);
    v.init();
    assert.deepEqual(v.request(m.submit), { route, message: m.submit });
    for (const key of ['receipt', 'history', 'patch', 'ask']) {
      assert.throws(() => v.receive(frame(key, 'event', routes.A, 999)), /STALE_VIEW/);
    }
    for (const field of ['submissionId', 'queueId', 'draftRevision']) {
      v.emit('receipt', undefined, { [field]: field === 'draftRevision' ? 4 : 'old' });
    }
    assert.equal(v.delivered.length, 5);
    v.emit('receipt', undefined, { accepted: false });
    v.emit('receipt');
    assert.equal(v.delivered.length, 6);
    assert.equal(v.delivered.at(-1).accepted, false);
    v.request({ ...m.submit, submissionId: 'next' });
    v.emit('receipt', undefined, { submissionId: 'next' });
    assert.equal(v.delivered.at(-1).accepted, true);
  }
});

test('queue, question and cancellation keep the original payload and execution', () => {
  const v = view();
  v.init();
  for (const name of ['edit','save','remove','cancelEdit','pick','preview','pause','resume']) {
    assert.deepEqual(v.request(m[name]), frame(name, 'request'));
  }
  v.emit('queue', undefined, { snapshot: { ...m.queue.snapshot, items: [], version: 8 } });
  const clicked = v.request(m.stop);
  v.receive({ ...frame('running', 'event', routes.A, 7), executionId: 'run-2' });
  assert.deepEqual(clicked, frame('stop', 'request'));
  assert.equal(v.request(m.stop).executionId, 'run-2');
  v.emit('ask'); // seq=7 is obsolete
  assert.throws(() => v.request(m.answer), /STALE_QUESTION/);
  v.emit('ask');
  assert.throws(() => v.request({ ...m.answer, route: 'normal' }), /STALE_QUESTION/);
  assert.deepEqual(v.request(m.answer), frame('answer', 'request'));
  v.emit('closed');
  assert.throws(() => v.request(m.answer), /STALE_QUESTION/);
});

test('Tauri bridge subscribes first, re-reads conflicts once, freezes stop and reports an incompatible peer once', async t => {
  globalThis.window = globalThis;
  t.after(() => { clearMocks(); delete globalThis.window; });
  const calls = [], errors = [], rendered = [];
  let target, channel;
  let index = 0;
  mockIPC((command, args) => {
    calls.push({ command, ...args });
    if (command === 'chat_subscribe') { target = args.route; channel = args.events; }
    if (args.frame?.message.type === 'queue/edit') throw 'QUEUE_CONFLICT';
    if (command === 'chat_unsubscribe') window.__TAURI_INTERNALS__.runCallback(channel.id, { end: true, index });
  });
  const adapter = tauriAdapter('alpha', error => errors.push(error));
  const port = adapter.open('main', event => rendered.push(event));
  port.postMessage(m.ready);
  await adapter.idle();
  assert.deepEqual(calls.map(c => c.command), ['chat_subscribe', 'chat_post']);
  /** Exercise the official Channel callback instead of handing raw messages to the UI. */
  function send(name, extra) {
    const message = { ...frame(name, 'event', target, index + 1), ...extra };
    window.__TAURI_INTERNALS__.runCallback(channel.id, { index: index++, message });
  }
  for (const name of data.initial) send(name, { initial: 9 });
  port.postMessage(m.edit);
  port.postMessage(m.stop);
  send('running', { executionId: 'run-2' });
  await adapter.idle();
  assert.deepEqual(calls.slice(2).map(c => c.frame.message.type), ['queue/edit', 'queue/read', 'user/cancel']);
  assert.equal(calls.at(-1).frame.executionId, 'run-1');
  assert.equal(rendered.length, 6);
  send('receipt', { route: routes.A });
  assert.deepEqual(errors, []);
  for (let i = 0; i < 2; i++) send('idle', { route: { ...target, version: 77 } });
  port.postMessage(m.submit);
  port.dispose();
  await adapter.idle();
  assert.deepEqual(errors, [UPDATE]);
  assert.equal(calls.length, 6);
  assert.equal(calls.at(-1).command, 'chat_unsubscribe');
  assert.equal(window.__TAURI_INTERNALS__.callbacks.size, 0);
});

test('a rejected submission unlocks only its original draft; an unconfirmed submission is not retried', () => {
  const v = view();
  v.init();
  const first = v.request(m.submit);
  assert.throws(() => v.request(m.submit), /SUBMISSION_PENDING/);
  v.rejectSubmission({ ...first.message, submissionId: 'different' });
  assert.equal(v.delivered.length, 5);
  v.rejectSubmission(first.message);
  assert.deepEqual(v.delivered.at(-1), { ...m.receipt, accepted: false });
  v.emit('receipt');
  assert.equal(v.delivered.length, 6);
  v.request({ ...m.submit, submissionId: 'second' });
});

test('a background area can persist its final patch without forwarding the old subscription', async t => {
  const sandbox = await createSandbox();
  t.after(sandbox.dispose);
  const path = join(sandbox.userData, 'alpha-main.jsonl');
  const a = view(routes.A), b = view(routes.B), returned = view(routes.A2);
  a.init();
  a.emit('append');
  b.init();
  // A fixture stands in for the future storage service. Record only the area event, not a UI subscription.
  for (const [index, key] of ['patch', 'final', 'idle'].entries()) {
    const packet = frame(key, 'event', routes.A, index + 7);
    const event = decode(packet, 'event', routes.A);
    await appendFile(path, JSON.stringify(event.message) + '\n');
    assert.throws(() => b.receive(packet), /STALE_VIEW/);
    assert.throws(() => returned.receive(packet), /STALE_VIEW/);
  }
  const events = (await readFile(path, 'utf8')).trim().split('\n').map(line => JSON.parse(line));
  assert.deepEqual(events, [m.patch, m.final, m.idle]);
  const final = events[1];
  const row = { ...m.append.message, segments: final.segments, pending: final.pending };
  for (const name of ['language','models','history','empty','idle']) {
    returned.emit(name, 12, name === 'history' ? { messages: [row] } : {});
  }
  assert.equal(returned.delivered[1].messages[0].segments[0].text, '已完成');
  assert.deepEqual(returned.delivered.at(-1), m.idle);
  assert.equal(b.delivered.length, 5);
});
