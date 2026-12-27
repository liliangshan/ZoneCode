// Offline checks of the synthetic specification, not a host implementation.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { createHash } from 'node:crypto';

const bytes = readFileSync(new URL('./remote-office-v1.json', import.meta.url));
const spec = JSON.parse(bytes);
const { frames: f } = spec;
const fields = ['computerId', 'workspacePath', 'chatArea', 'conversationId', 'target', 'targetVersion'];
const mount = ['bindingId', 'ownerRevision', 'epoch', 'mountId'];
const route = [...fields, ...mount];
function equalFields(left, right, keys) {
  for (const key of keys) {
    assert(Object.hasOwn(left, key) && Object.hasOwn(right, key), key);
    assert.equal(left[key], right[key], key);
  }
}

// This digest identifies the frozen file, not a credential or authorization proof.
test('R0 version and exact v0/v1 routes, acknowledgements and original retry identity', () => {
  assert.equal(spec.version, 1);
  assert.equal(createHash('sha256').update(bytes).digest('hex'), '10a9bca440762e5fe5c000fd344f8e37ea4b3d980c53d5dd6aca0a9b58ea2957');
  assert.equal(Object.keys(f).length, 21);
  for (const bit of spec.capabilities.hostRequired) {
    assert.equal(f.v0Hello[bit], undefined);
    assert.equal(f.v1Hello[bit], true);
  }
  for (const bit of spec.capabilities.queueRequired) assert(f.v0Hello[bit] && f.v1Hello[bit]);
  for (const bit of spec.capabilities.optional) assert.equal(f.v1Hello[bit], false);
  for (const [name, frame] of Object.entries(f)) {
    if (name.startsWith('v0')) for (const key of ['bindingId', 'ownerRevision', 'mountId', 'viewRevision']) assert(!Object.hasOwn(frame, key));
    if (frame.mountId !== undefined) assert.match(frame.mountId, /^[1-9][0-9]*$/);
    if (frame.deadline) assert(frame.deadline > spec.referenceTimeMs);
    if (name !== 'v1Hello') assert(!Object.hasOwn(frame, 'resumeToken'));
  }
  equalFields(f.v0Status, f.v0Registered, [...fields, 'requestId']);
  equalFields(f.v0Request, f.v0Reply, [...fields, 'epoch', 'browserId', 'requestId', 'relayId']);
  for (const [request, ack] of [[f.v1Attach, f.v1Attached], [f.v1Detach, f.v1Detached]]) {
    equalFields(request, ack, [...mount, 'requestId']);
  }
  assert.deepEqual(f.v1Attach.targets.map(t => t.chatArea), ['main', 'parallel']);
  equalFields(f.v1Status, f.v1Registered, [...route, 'requestId', 'seq']);
  equalFields(f.v1Request, f.v1Reply, [...route, 'browserId', 'requestId', 'relayId']);
  equalFields(f.v1Status, f.v1Request, route);
  const result = ['queueId', 'itemId', 'runId', 'status'];
  equalFields(f.v1Ended, f.v1Retry, [...fields, 'bindingId', 'ownerRevision', ...result, 'occurredAt']);
  assert.notEqual(f.v1Ended.epoch, f.v1Retry.epoch);
  equalFields(f.v1Retry, f.v1Saved, [...route, ...result]);
  assert(!Object.hasOwn(f.v1Saved, 'occurredAt'));
  assert(!Object.hasOwn(f.v0RunSaved, 'queueId'));
  assert(f.viewerStop.viewRevision && !f.viewerStop.mountId && !f.viewerStop.relayId);
});

test('R0 frames: materialize the proposed negative cases before any JSON parser can lose duplicate keys', () => {
  const cases = new Map();
  for (const v of spec.vectors) {
    assert(!cases.has(v.id) && Object.hasOwn(f, v.frame));
    const body = { ...f[v.frame], ...v.set };
    for (const key of v.omit ?? []) { assert(Object.hasOwn(body, key)); delete body[key]; }
    let raw = JSON.stringify(body);
    if (v.appendRaw) raw = raw.slice(0, -1) + ',' + v.appendRaw + '}';
    assert(Buffer.byteLength(raw) <= 64 * 1024);
    cases.set(v.id, { raw, body, expected: v.expect });
  }
  assert.equal(cases.size, 18);
  for (const id of ['old-owner-high', 'old-mount-high']) {
    const { body, expected } = cases.get(id);
    assert(body.seq > f.v1Status.seq);
    assert.equal(expected, body.ownerRevision !== f.v1Status.ownerRevision ? 'STALE_OWNER' : 'STALE_MOUNT');
  }
  assert.equal(cases.get('duplicate-field').raw.match(/"seq":/g).length, 2);
  assert.notEqual(cases.get('wrong-relay').body.relayId, f.v1Request.relayId);
  assert.equal(cases.get('legacy-view').body.viewRevision, undefined);
  assert.equal(cases.get('legacy-view').expected, 'VIEW_UPGRADE_REQUIRED');
  assert.equal(cases.get('old-saved').expected, 'keepPending');
});

// A small oracle for these inputs only. Do not feed candidate keys to a real
// authorization API, or use URL(), which can erase dot segments before validation.
function segments({ uri, platform }) {
  const match = /^(file|vscode-remote):\/\/([^/?#]*)(\/[^?#]*)$/u.exec(uri);
  if (!match || match[2].includes('@') || (match[1] === 'vscode-remote' && !match[2])) return 'INVALID_PATH';
  const [, scheme, authority, path] = match;
  if (scheme === 'file' && authority) return 'DIRECTORY_REVIEW_REQUIRED';
  const parts = path.slice(1).split('/');
  if (parts.at(-1) === '') parts.pop();
  let decoded;
  try { decoded = parts.map(decodeURIComponent); } catch { return 'INVALID_PATH'; }
  if (decoded.some(s => !s || s === '.' || s === '..' || /[\\/\p{Cc}]/u.test(s))) return 'INVALID_PATH';
  const root = platform === 'windows' && scheme === 'file' ? decoded.shift()?.toUpperCase() : '/';
  if (root !== '/' && !/^[A-Z]:$/.test(root)) return 'INVALID_PATH';
  return [scheme, authority, root, ...decoded];
}

test('R0 URI vectors retain original spellings, reject malformed segments and never authorize a candidate', () => {
  const roots = new Map();
  for (const row of spec.directories) {
    assert(!roots.has(row.id));
    const exact = segments(row);
    assert.deepEqual(exact, row.exact ?? row.expect, row.id);
    roots.set(row.id, exact);
  }
  assert.equal(roots.size, 33);
  // ASCII case + composed accent are the two ambiguity probes here, not a
  // production implementation of the pinned Unicode case folding algorithm.
  const candidate = a => JSON.stringify(a.map((s, i) => i < 3 ? s : s.normalize('NFC').toLowerCase()));
  for (const pair of spec.pairs) {
    const a = roots.get(pair.left), b = roots.get(pair.right);
    assert(Array.isArray(a) && Array.isArray(b));
    const result = JSON.stringify(a) === JSON.stringify(b) ? 'same' :
      candidate(a) === candidate(b) ? 'DIRECTORY_REVIEW_REQUIRED' : 'different';
    assert.equal(result, pair.expect, pair.left);
  }
  assert.equal(spec.identity.autoGrantCandidate, false);
  assert.equal(spec.identity.rewriteWorkspacePath, false);
  assert.equal(spec.identity.concurrentAliasGrantsMax, 1);
});

// The three implementations (controller, desktop and extension) must reproduce these digests byte for byte.
test('directory key v1: shared roots keep every R0 row and match an independent digest', () => {
  const raw = readFileSync(new URL('./directory-key-v1.json', import.meta.url));
  assert.equal(createHash('sha256').update(raw).digest('hex'), '1aa87ccf8ef194902fb7e3079bc2dd444bc9a4970b72e8028b1f4df1ae5efab1');
  const { version, roots, relations } = JSON.parse(raw);
  assert.deepEqual([version, roots.length, relations.length], [1, 46, 21]);
  for (const [i, row] of spec.directories.entries()) {
    const { id, platform, uri, parts, expect } = roots[i];
    assert.deepEqual([id, platform, uri, parts ?? expect], [row.id, row.platform, row.uri, row.exact ?? row.expect]);
  }
  const keys = new Map();
  for (const row of roots) {
    assert(!keys.has(row.id) && Array.isArray(row.parts) !== Boolean(row.expect), row.id);
    if (!row.parts) { keys.set(row.id, row.expect); continue; }
    const fields = ['1', ...row.parts].flatMap(field => {
      const text = Buffer.from(field), length = Buffer.alloc(4);
      length.writeUInt32BE(text.length);
      return [length, text];
    });
    assert.equal(row.key, createHash('sha256').update(Buffer.concat(fields)).digest('hex'), row.id);
    keys.set(row.id, row.key);
  }
  // Proven equal text always shares a key. Similar names never do: they need evidence or the user's answer.
  for (const { left, right, leftCase, leftUnicode, expect } of relations) {
    const equal = keys.get(left) === keys.get(right);
    assert(equal ? expect === 'same' : expect !== 'same' || leftCase === 'insensitive' || leftUnicode === 'insensitive', left);
  }
});

test('R0 handoff inputs separate process hints, proof, correlated liveness and explicit recovery', () => {
  const { current, cases } = spec.handoff;
  assert.equal(new Set(cases.map(c => c.id)).size, 12);
  for (const c of cases) {
    if (c.expect === 'swapOnce') {
      assert.equal(c.processId, current.processId);
      assert.equal(c.previousConnectionId, current.connectionId);
      assert.equal(c.proof, 'valid');
      assert.equal(c.probe, 'none');
      if (c.attempts > 1) assert.equal(c.maxWinners, 1);
    } else if (c.probe === 'matched') assert.equal(c.expect, 'INSTANCE_IN_USE');
    else if (c.probe === 'blocked' || c.probe === 'unsent') assert.equal(c.expect, 'PROBE_INDETERMINATE');
    else if (c.expect === 'compareAndSwap') {
      assert.equal(c.probe, 'written-timeout');
      assert(c.elapsedMs >= current.probeTimeoutMs);
    }
  }
  const legacy = spec.migration.find(m => m.id === 'legacy-no-pair-ui');
  assert(!legacy.hostBindingV1 && !legacy.pairingUI);
  assert.equal(legacy.expect, 'EXTENSION_UPGRADE_REQUIRED');
  assert.equal(legacy.minimumVersion, null);
  assert.equal(spec.migration.find(m => m.unresolved).expect, 'REVIEW_REQUIRED');
});

test('R0 budget arithmetic: retain the stricter history, no full reset on partial expiry or invalid evidence', () => {
  const { classes, localLimit, cases } = spec.budget;
  assert.equal(Object.values(classes).reduce((sum, n) => sum + n, 0), localLimit);
  assert.deepEqual(f.v1Hello.frameBudget, cases.find(c => c.id === 'partial').snapshot);
  for (const c of cases) {
    const { windowMs: window, limit, remaining, nextAvailableInMs: next, fullyReleasedInMs: full } = c.snapshot ?? {};
    const valid = [window, limit, remaining, next, full].every(Number.isSafeInteger) &&
      limit > 0 && window > 0 && remaining >= 0 && remaining <= limit && next >= 0 && next <= full && full <= window &&
      (remaining === limit ? next === 0 && full === 0 : next > 0);
    const capacity = valid ? Math.max(0, Math.min(localLimit, limit) - Math.max(c.localUsed ?? 0, limit - remaining)) : 0;
    assert.equal(capacity, c.allow, c.id);
    if (!valid) assert(['recover', 'waitForEvidence', 'cooldownOnce'].includes(c.action));
    if (valid && !capacity) assert.equal(c.action, 'requery');
  }
});
