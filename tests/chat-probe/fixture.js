// @ts-check
/** @import { Area, Message } from '../../packages/chat-protocol/index.ts' */
/** @typedef {{queueId: string, submissionId: string, draftRevision: number}} Submission */
/** @typedef {Submission & {type: 'queue/submit', text: string}} Submit */
/** @typedef {Submission & {type: 'queue/receipt', accepted: boolean, kind: 'saved'|'written'}} Receipt */
/** @typedef {{queueId: string, itemId: string, executionId: string}} Stop */
/** @typedef {{id: string, role: string, createdAt: number, pending?: boolean, text?: string,
 *   segments: {id: string, kind: string, text: string}[]}} Row */
/** @typedef {(message: Message, executionId?: string) => void} Deliver */

/** Create one browser fixture per view. The host outlives the renderer, including in-flight replies.
 * @param {Area} view */
export function fixture(view) {
  const status = /** @type {HTMLOutputElement} */ (document.querySelector('output'));
  const nextPatch = /** @type {HTMLButtonElement} */ (document.querySelector('#patch'));
  const queueId = `probe-${view}`;
  /** @type {Row[]} */
  const history = [{ id: 'initial', role: 'assistant', createdAt: 1,
    segments: [{ id: 'intro', kind: 'text', text: view === 'main'
      ? 'Offline chat fixture. Send a message, then step through the two patches.' : 'Parallel chat fixture.' }] }];
  const chunks = ['First fragment.', 'Second fragment.'];
  /** @type {Message[]} */
  const trace = [];
  let generation = 0;
  let version = 1;
  /** @type {{itemId: string, executionId: string, reply: Row, text: string, count: number} | null} */
  let active = null;
  /** @type {Deliver} */
  let send;
  let submissions = 0;

  /** Emit an observable summary of each fixture action.
   * @param {string} type @param {Record<string, unknown>} [fields] */
  function record(type, fields = {}) {
    trace.push({ type, generation, ...fields });
    status.textContent = `View ${generation} · ${submissions} sent · ${fields.label ?? type}`;
    nextPatch.disabled = !active || active.count >= chunks.length;
  }

  /** Project active execution state into the display-only queue snapshot. */
  function snapshot() {
    const items = active ? [{ itemId: active.itemId, state: 'running', revision: 1,
      text: active.text, sequence: 1 }] : [];
    send({ type: 'queue/snapshot', snapshot: { queueId, version, items, paused: null } });
    send({ type: 'chat/running', running: Boolean(active) }, active?.executionId);
  }

  /** Count every request, including duplicates rejected by this fixture.
   * @param {Submit} message */
  function submit(message) {
    const { submissionId, draftRevision, text } = message;
    const accepted = !active && message.queueId === queueId && Boolean(text);
    const number = ++submissions;
    if (accepted) {
      const reply = { id: `reply-${number}`, role: 'assistant', createdAt: Date.now(), pending: true, segments: [] };
      active = { itemId: `item-${number}`, executionId: `run-${number}`, reply, text, count: 0 };
      const user = { id: `user-${number}`, role: 'user', createdAt: Date.now(), text, segments: [] };
      history.push(user, reply);
      version++;
      for (const row of [user, reply]) send({ type: 'message/append', message: row });
      snapshot();
    }
    record(message.type, { submissionId, text, accepted, executionId: active?.executionId,
      label: accepted ? `Running ${active?.executionId}` : 'Rejected' });
    /** @type {Receipt} */
    const receipt = { type: 'queue/receipt', queueId, submissionId, draftRevision, accepted, kind: 'saved' };
    send(receipt);
  }

  /** Deliver each fragment separately, updating the same segment. */
  function patch() {
    if (!active || active.count >= chunks.length) return;
    const text = chunks.slice(0, ++active.count).join(' ');
    const segments = [{ id: 'body', kind: 'text', text }];
    active.reply.segments = segments;
    send({ type: 'message/patch', id: active.reply.id, segments, pending: true });
    record('message/patch', { executionId: active.executionId, text, label: `Patch ${active.count}/2` });
  }

  /** Apply only the captured stop, even if a later execution has started.
   * @param {Stop} target */
  function stop(target) {
    if (!active || target.queueId !== queueId || target.itemId !== active.itemId ||
        target.executionId !== active.executionId) return false;
    active.reply.pending = false;
    active = null;
    version++;
    snapshot();
    send({ type: 'session/init', replace: true, historyOnly: true, messages: history });
    record('stopped', { ...target, label: `Stopped ${target.executionId}` });
    return true;
  }

  /** Consume the unchanged chat payload and bind stops to their current execution.
   * @param {Submit | {type: 'webview/ready'|'queue/read'} | {type: 'user/cancel', queueItemId: string} |
   *   {type: 'imageGeneration/configGet'|'imageGeneration/tasksList', requestId: string}} message */
  function receive(message) {
    switch (message.type) {
      case 'webview/ready':
        send({ type: 'i18n/update', language: document.querySelector('iframe')?.contentDocument?.documentElement.lang || 'en' });
        send({ type: 'session/init', replace: true, messages: history, cliPath: 'offline-fixture' });
        send({ type: 'models/snapshot', normalModels: [], taskFlowModels: [], compactionModels: [], currentNormal: null,
          currentTaskFlow: { enabled: false, modelId: '' }, currentCompaction: { enabled: false, modelId: '' } });
        snapshot();
        record(message.type, { label: active ? `Running ${active.executionId}` : 'Ready' });
        break;
      case 'imageGeneration/configGet':
        send({ type: 'imageGeneration/state', requestId: message.requestId,
          state: { providers: [], config: { enabled: false, revision: 0, modelId: '', source: 'provider' } } });
        break;
      case 'imageGeneration/tasksList':
        send({ type: 'imageGeneration/taskUpdate', requestId: message.requestId, scopeId: view, tasks: [] });
        break;
      case 'queue/read': snapshot(); break;
      case 'queue/submit': submit(message); break;
      case 'user/cancel': {
        if (!active || message.queueItemId !== active.itemId) return;
        const target = { queueId, itemId: message.queueItemId, executionId: active.executionId };
        record(message.type, target);
        stop(target);
        break;
      }
    }
  }

  return { trace, patch, stop, receive, connect(/** @type {Deliver} */ deliver) { generation++; send = deliver; } };
}
