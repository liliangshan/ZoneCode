import contract from './contract.json' with { type: 'json' };

export type Area = 'main' | 'parallel';
export type Route = Readonly<{ version: number; projectId: string; chatArea: Area; subscription: string }>;
type Fields = Record<string, unknown>;
export type Message = Fields & { type: string };
export interface Frame {
  route: Route;
  message: Message;
  executionId?: string;
  /** Host channel sequence, independent of the queue version. */
  seq?: number;
  /** Only the five members of the initial snapshot carry this common revision. */
  initial?: number;
}
export const VERSION = contract.version;
export const UPDATE = '聊天协议版本不兼容，请更新 ZoneCode 后重试。';

/** Reject arrays and null where the contract requires an object. */
function object(value: unknown): value is Fields {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}
/** Identifiers are opaque strings, not display names or numeric indices. */
function id(value: unknown): value is string {
  return typeof value === 'string' && value.trim().length > 0;
}
/** Keep sequence and revision comparisons lossless across JavaScript and Rust. */
function uint(value: unknown): value is number {
  return typeof value === 'number' && Number.isSafeInteger(value) && value >= 0;
}
/** Interpret the field rules shared with Rust. */
function matches(rule: string, value: unknown): boolean {
  switch (rule) {
    case 'id': return id(value);
    case 'uint': return uint(value);
    case 'object': return object(value);
    case 'nullableObject': return value === null || object(value);
    case 'array': return Array.isArray(value);
    case 'string': case 'boolean': return typeof value === rule;
    default: return typeof value === 'string' && rule.split('|').includes(value);
  }
}
const counters = ['inputTokens', 'outputTokens', 'cacheReadInputTokens', 'cacheCreationInputTokens'] as const;
function validRequestUsage(m: Fields) {
  const s = m.summary;
  if (!object(s) || !object(s.context) || !uint(m.usageRevision) || m.usageRevision === 0) return false;
  const c = s.context;
  return c.requestId === m.modelRequestId && c.executionId === m.executionId &&
    matches('main|child|compaction', c.origin) && (c.origin === 'child' ? id(c.parentCallId) : !('parentCallId' in c)) &&
    counters.every(key => s[key] === null || uint(s[key])) && counters.some(key => uint(s[key]));
}

// Task snapshots are a smaller, read-only subset of the legacy message schema.
// Reject unexpected payloads even on a harmless-looking text or usage part.
const fieldsOnly = (value: Fields, names: string) => Object.keys(value).every(key => names.split(' ').includes(key));
function taskPart(p: Fields) {
  const common = 'id kind executionId modelRequestId final';
  if (p.kind === 'text') return fieldsOnly(p, common+' text notice') && typeof p.text === 'string' &&
    (p.notice === undefined || (typeof p.notice === 'boolean' && !(p.notice && p.final)));
  if (p.kind === 'compaction') return fieldsOnly(p, common);
  if (p.kind === 'usage') {
    const u = p.usage;
    return fieldsOnly(p, common+' native usage usageRevision origin completedAtMs elapsedMs') && p.native === true && object(u) &&
      (p.elapsedMs === undefined || (id(p.modelRequestId) && uint(p.elapsedMs))) &&
      (p.completedAtMs === undefined || (id(p.modelRequestId) && uint(p.completedAtMs) && p.completedAtMs > 0 && p.completedAtMs <= 8_640_000_000_000_000)) &&
      fieldsOnly(u,counters.join(' ')) && counters.every(k=>u[k] === null || uint(u[k])) && counters.some(k=>uint(u[k])) &&
      (p.origin === undefined || matches('main|child|compaction',p.origin)) && (!p.final || !p.origin || p.origin === 'main') &&
      (p.modelRequestId ? uint(p.usageRevision) && p.usageRevision > 0 : p.usageRevision === undefined);
  }
  const t = p.tool;
  if (p.kind !== 'tool' || !fieldsOnly(p, common+' tool boundary delivery') || !object(t) ||
      !fieldsOnly(t,'id name status summaryOnly isError imageTokens external call') || t.summaryOnly !== true ||
      !matches('Read|Write|Edit|Bash|Grep|Glob|WebSearch|WebFetch|TodoWrite|NotebookEdit|AskUserQuestion|Agent|Task|Workflow|Tool',t.name) ||
      !matches('pending|running|success|failed|queued|not_run|unknown',t.status) || (t.id !== undefined && !id(t.id)) ||
      (t.call !== undefined && !id(t.call)) ||
      (t.external !== undefined && !(object(t.external) && fieldsOnly(t.external,'service tool') && id(t.external.service) && id(t.external.tool))) ||
      (t.isError !== undefined && t.isError !== (t.status === 'failed')) || (p.boundary !== undefined && !uint(p.boundary))) return false;
  if (p.delivery !== true) return (p.delivery === undefined || p.delivery === false) && t.imageTokens === undefined;
  return t.name === 'Read' && t.status === 'success' && Array.isArray(t.imageTokens) && t.imageTokens.length > 0 &&
    t.imageTokens.length <= 16 && t.imageTokens.every(s=>typeof s === 'string' && /^[\da-f]{8}-(?:[\da-f]{4}-){3}[\da-f]{12}$/i.test(s));
}

/** New task projections are read-only snapshots. A segment needs an alias of this task,
 * and only the settling execution may contain final references. */
function validKeptStep(q: Fields, head: unknown) {
  const k = q.keptStep;
  return q.paused === 'manual' && q.version !== 0 && object(head) && head.state === 'waiting' && head.executionId == null &&
    id(head.displayAnchor) && object(k) && fieldsOnly(k,'format executionId generation turn') && k.format === 1 &&
    id(k.executionId) && uint(k.generation) && k.generation > 0 && k.generation === q.generation &&
    uint(k.turn) && k.turn > 0 && k.turn <= 1_000_000 && head.displayTurn === k.turn;
}

function validKeptSteps(q:Fields, head:unknown) {
  if(!Array.isArray(q.keptSteps) || !q.keptSteps.length || q.keptSteps.length>4096 || !uint(q.generation) || !q.generation ||
    q.paused!=='manual' || !q.version || !object(head) || head.state!=='waiting' || head.executionId!=null || !id(head.displayAnchor) ||
    !uint(head.displayTurn) || head.displayTurn>1_000_000) return false;
  const ids=new Set<string>();let prior=0;
  for(const k of q.keptSteps){
    if(!object(k)||!fieldsOnly(k,'format executionId generation turn')||k.format!==1||!id(k.executionId)||ids.has(k.executionId)||
      !uint(k.generation)||!k.generation||k.generation>q.generation||!uint(k.turn)||k.turn<=prior||k.turn>head.displayTurn)return false;
    ids.add(k.executionId);prior=k.turn;
  }
  const last=q.keptSteps.at(-1);
  return q.keptStep===undefined || (object(q.keptStep) && last.turn===q.keptStep.turn && last.executionId===q.keptStep.executionId && last.generation===q.keptStep.generation);
}

function validTask(r: Fields, project: string) {
  if (!('taskView' in r)) return true;
  const v = r.taskView;
  if (!object(v) || !fieldsOnly(v,'format projectId queueId itemId anchorId viewRevision elapsedMs executionAliases phase truncated clearTail clearGaps phaseVersion phaseLink') ||
      ('truncated' in v && typeof v.truncated !== 'boolean') || v.format !== 1 || v.projectId !== project || !id(v.queueId) || !id(v.itemId) || !id(v.anchorId) ||
      r.id !== `cli-reply-${v.anchorId}` || ('role' in r && r.role !== 'assistant') ||
      !uint(v.viewRevision) || !v.viewRevision || !matches('running|betweenSteps|paused|review|succeeded|failed|cancelled|cleared',v.phase) ||
      (v.elapsedMs != null && !uint(v.elapsedMs)) || !Array.isArray(v.executionAliases) || !Array.isArray(r.segments)) return false;
  if (v.phase === 'cleared' && (r.pending !== false || v.viewRevision < 2_000_000 || v.viewRevision % 1_000_000 !== 0)) return false;
  const aliases = new Set(v.executionAliases), ids = new Set<string>();
  if ('phaseVersion' in v && (!uint(v.phaseVersion) || !v.phaseVersion || (v.phase !== 'paused' && !(v.phase === 'review' && 'phaseLink' in v)) || r.pending !== false ||
      v.viewRevision < 1_999_999 || v.viewRevision % 1_000_000 !== 999_999)) return false;
  if ('phaseLink' in v) {
    const l = v.phaseLink;
    if (!v.phaseVersion || !object(l) || !fieldsOnly(l,'format executionId generation turn') || l.format !== 1 ||
        !id(l.executionId) || aliases.has(l.executionId) || !uint(l.generation) || !l.generation ||
        !uint(l.turn) || l.turn > 1_000_000 || l.turn <= Math.floor(v.viewRevision/1_000_000)) return false;
  }
  if ('clearGaps' in v) {
    const gaps = v.clearGaps, end = v.viewRevision / 1_000_000;
    if (v.phase !== 'cleared' || 'clearTail' in v || !object(gaps) || !fieldsOnly(gaps,'format start entries') ||
        gaps.format !== 1 || !uint(gaps.start) || !gaps.start || !Array.isArray(gaps.entries) || !gaps.entries.length ||
        aliases.size + gaps.entries.length > 4096 || end > 1_000_001 || end !== gaps.start + aliases.size + gaps.entries.length) return false;
    let prior = gaps.start - 1;
    const seen = new Set(aliases);
    for (const g of gaps.entries) {
      if (!object(g) || !fieldsOnly(g,'ordinal executionId') || !uint(g.ordinal) || g.ordinal <= prior || g.ordinal >= end ||
          !id(g.executionId) || seen.has(g.executionId)) return false;
      prior = g.ordinal; seen.add(g.executionId);
    }
    if ((gaps.entries[0].ordinal === gaps.start ? gaps.entries[0].executionId : v.executionAliases[0]) !== v.anchorId) return false;
  }
  if ('clearTail' in v) {
    const tail = v.clearTail;
    if (v.phase !== 'cleared' || v.executionAliases[0] !== v.anchorId || v.viewRevision > 1_000_001_000_000 ||
        !Array.isArray(tail) || !tail.length || !tail.every(id) || aliases.size + tail.length > 4096 ||
        v.viewRevision / 1_000_000 <= aliases.size + tail.length || new Set([...aliases,...tail]).size !== aliases.size + tail.length) return false;
  }
  const last = v.executionAliases.at(-1);
  return aliases.size > 0 && aliases.size <= 4096 && aliases.size === v.executionAliases.length && v.executionAliases.every(id) &&
    r.segments.every(p => object(p) && id(p.id) && !ids.has(p.id) && !!ids.add(p.id) && aliases.has(p.executionId) &&
      taskPart(p) && (!('final' in p) || typeof p.final === 'boolean') &&
      (!p.final || (p.executionId === last && v.phase === 'succeeded' && (p.kind === 'text' || p.kind === 'usage'))));
}

/** Projection rows have neither an execution capability nor a payload. Active
 * rows must join the authoritative queue; a terminal cannot masquerade as one. */
function validBatch(q: Fields, items: Fields[]) {
  const b = q.batch;
  if (b === undefined) return true;
  if (!object(b) || !fieldsOnly(b,'format atVersion id phase total completed currentItemId rows') ||
      b.format !== 1 || b.atVersion !== q.version || !id(b.id) || !Array.isArray(b.rows) ||
      !b.rows.length || b.total !== b.rows.length) return false;
  const active = items.filter(i => !i.imageTaskId && !i.directOnly);
  const seen = new Set<string>();
  let number = 0, completed = 0, cursor = 0;
  for (const r of b.rows) {
    if (!object(r) || !fieldsOnly(r,'itemId number title attachmentCount state canReadDetail terminalExecutionId resultPreview previewTruncated') ||
        ('terminalExecutionId' in r && (!r.canReadDetail || !id(r.terminalExecutionId))) ||
        !id(r.itemId) || seen.has(r.itemId) || !uint(r.number) || r.number <= number || typeof r.title !== 'string' ||
        [...r.title].length > 120 || !uint(r.attachmentCount) || typeof r.canReadDetail !== 'boolean' ||
        (r.resultPreview !== undefined && (r.state !== 'succeeded' || typeof r.resultPreview !== 'string' || [...r.resultPreview].length > 160)) ||
        (r.previewTruncated !== undefined && typeof r.previewTruncated !== 'boolean')) return false;
    seen.add(r.itemId); number = r.number;
    if (r.itemId === active[cursor]?.itemId) {
      if (r.state !== active[cursor++]!.state || r.canReadDetail || r.resultPreview !== undefined) return false;
    } else if (!matches('succeeded|failed|cancelled|skipped',r.state)) return false;
    if (r.state === 'succeeded') completed++;
  }
  const phase = active.length ? active[0]!.state === 'unknown' ? 'review' : q.paused ? 'paused' : 'active'
    : completed === b.total ? 'succeeded' : 'ended';
  return cursor === active.length && b.currentItemId === active[0]?.itemId && b.completed === completed && b.phase === phase;
}

/** History never accepts a filesystem locator or a project override. */
export function validHistory(m: Fields): boolean {
  if (!id(m.queryId)) return false;
  if (m.type === 'taskHistory/cancel') return fieldsOnly(m,'type queryId');
  if (m.type === 'taskHistory/list') return fieldsOnly(m,'type queryId snapshotId cursor') && id(m.snapshotId) && (m.cursor == null || id(m.cursor));
  const t = m.target;
  if (m.type === 'taskHistory/detail') return fieldsOnly(m,'type queryId target') && object(t) && (t.kind === 'history'
    ? fieldsOnly(t,'kind entryId snapshotId') && id(t.entryId) && id(t.snapshotId)
    : t.kind === 'batch' && fieldsOnly(t,'kind queueId generation batchId itemId executionId') && uint(t.generation) && t.generation > 0 &&
      id(t.queueId) && id(t.batchId) && id(t.itemId) && id(t.executionId));
  if (m.type !== 'taskHistory/result') return false;
  if (m.state === 'page') return fieldsOnly(m,'type queryId state rows nextCursor') && (m.nextCursor == null || id(m.nextCursor)) &&
    Array.isArray(m.rows) && m.rows.length <= 10 && m.rows.every(r => object(r) && fieldsOnly(r,'entryId chatArea conversation completedAtMs outcome title endedReason') &&
    (r.endedReason === undefined || matches('moved|identity|target|revoked|unclear|signedOut|otherAccount|unproven|unknown',r.endedReason)) &&
    id(r.entryId) && id(r.conversation) && matches('main|parallel',r.chatArea) && uint(r.completedAtMs) && r.completedAtMs <= 8640000000000000 &&
    matches('succeeded|failed|cancelled|skipped',r.outcome) && typeof r.title === 'string' && [...r.title].length <= 120);
  if (!fieldsOnly(m,'type queryId state detail')) return false;
  const d = m.detail;
  if (m.state !== 'ready') return d == null && matches('error|invalid|missing|unavailable|skipped',m.state);
  const text = (s: unknown) => typeof s === 'string' && [...s].length <= 64000;
  return object(d) && fieldsOnly(d,'original attachments replies answer truncated missingReplies') && (d.missingReplies === undefined || d.missingReplies === true) && typeof d.truncated === 'boolean' &&
    text(d.original) && text(d.answer) && Array.isArray(d.replies) && d.replies.length <= 200 && d.replies.every(text) && text(d.replies.join('')) &&
    Array.isArray(d.attachments) && d.attachments.length <= 32 && d.attachments.every(s => id(s) && !/[\\/:\x00-\x1f]/.test(s) && [...s].length <= 255) &&
    new TextEncoder().encode(JSON.stringify(d)).length <= 1048576;
}

/** Only the committed prefix may be completed. Continuation metadata carries
 * display counts and time, never a native ticket or an executable prompt. */
function validFlow(s: unknown): boolean {
  if (s === null) return true;
  if (!object(s) || !fieldsOnly(s,'queueId itemId revision version completed paused workflow continuation') ||
      !id(s.itemId) || !id(s.queueId) || !uint(s.version) || !uint(s.revision) || !uint(s.completed) ||
      (s.paused != null && !id(s.paused)) || !object(s.workflow) || !fieldsOnly(s.workflow,'title summary tasks')) return false;
  const tasks = s.workflow.tasks, done = s.completed, seen = new Set<string>();
  if (!Array.isArray(tasks) || !tasks.length || tasks.length > 128 || done > tasks.length ||
      !tasks.every((t,i)=>object(t) && fieldsOnly(t,'id title description status') && id(t.id) && !seen.has(t.id) && !!seen.add(t.id) &&
        id(t.title) && (t.description === undefined || typeof t.description === 'string') &&
        (i < done ? t.status === 'completed' : i === done ? matches('pending|in_progress',t.status) : t.status === 'pending'))) return false;
  const c = s.continuation;
  return c === undefined || (object(c) && fieldsOnly(c,'stepId retriesUsed reason requiresReview remainingMs') &&
    c.stepId === tasks[done]?.id && uint(c.retriesUsed) && c.retriesUsed <= 3 &&
    matches('ready|advance|retry|exhausted|review|hold|maintenance',c.reason) && c.requiresReview === (c.reason === 'review') &&
    (c.reason !== 'exhausted' || (c.retriesUsed === 3 && s.paused === 'noProgress')) &&
    (c.reason !== 'retry' || c.retriesUsed < 3) && (c.remainingMs === undefined ||
      (s.paused == null && matches('advance|retry',c.reason) && uint(c.remainingMs) && c.remainingMs <= 4000)));
}

export type NativeTodos = {
  format: 1; projectId: string; queueId: string; contextGeneration: number; rebuild?: number; revision: number; truncated: boolean;
  todos: {content: string; status: 'pending'|'in_progress'|'completed'; activeForm?: string}[];
};
/** A display snapshot, never tool arguments, a result or a command. */
export function validTodos(s: unknown, project: string): s is NativeTodos {
  const text = (v: unknown) => id(v) && [...v].length <= 500 && !/[\x00-\x1f\x7f-\x9f]/.test(v);
  return object(s) && fieldsOnly(s,'format projectId queueId contextGeneration rebuild revision truncated todos') &&
    (!('rebuild' in s) || (uint(s.rebuild) && s.rebuild > 0)) &&
    s.format === 1 && s.projectId === project && id(s.queueId) && uint(s.contextGeneration) &&
    uint(s.revision) && s.revision > 0 && typeof s.truncated === 'boolean' &&
    Array.isArray(s.todos) && s.todos.length <= 100 && s.todos.every(t => object(t) &&
      fieldsOnly(t,'content status activeForm') && text(t.content) && matches('pending|in_progress|completed',t.status) &&
      (!('activeForm' in t) || text(t.activeForm)));
}

/** Validate the nested fields used by the renderer and by host routing. */
function validBody(m: Fields, project: string): boolean {
  if (String(m.type).startsWith('taskHistory/')) return validHistory(m);
  const segments = (s: unknown) => Array.isArray(s) && s.every(part => object(part) && id(part.id) && id(part.kind) &&
    (!('modelRequestId' in part) || (id(part.modelRequestId) && id(part.executionId) &&
      (!('requestId' in part) || part.requestId === part.modelRequestId))));
  const row = (r: unknown) => object(r) && id(r.id) && matches('user|assistant|system|tool', r.role) &&
    (r.segments === undefined || segments(r.segments)) && validTask(r, project);
  if ('attachments' in m && m.attachments !== undefined && !Array.isArray(m.attachments)) return false;
  if ('pending' in m && typeof m.pending !== 'boolean') return false;
  switch (m.type) {
    case 'session/init': return Array.isArray(m.messages) && m.messages.every(row);
    case 'message/append': return row(m.message);
    case 'request/usage': return validRequestUsage(m);
    case 'message/patch': return segments(m.segments) && validTask(m, project);
    case 'queue/submit': return id(m.text) || (Array.isArray(m.attachments) && m.attachments.length > 0);
    case 'queue/continueItem': return fieldsOnly(m, 'type queueId version generation itemId revision executionId') &&
      m.generation !== 0 && m.revision !== 0 && m.version !== 0;
    case 'queue/edit': return m.action !== 'save' || typeof m.text === 'string';
    case 'taskFlow/status': return validFlow(m.snapshot);
    case 'nativeTodos/snapshot': return fieldsOnly(m,'type snapshot') && validTodos(m.snapshot,project);
    case 'queue/activity': return uint(m.generation) && m.generation > 0 && uint(m.activitySeq) &&
      (m.activitySeq === 0 ? !('lastModelResponseAtMs' in m) && uint(m.clockRevision) && m.clockRevision > 0 :
        uint(m.lastModelResponseAtMs) && m.lastModelResponseAtMs <= 8_640_000_000_000_000) &&
      (!('elapsedMs' in m) || uint(m.elapsedMs)) && (!('counting' in m) || typeof m.counting === 'boolean') &&
      (!('clockRevision' in m) || uint(m.clockRevision)) && (!('waitingFor' in m) || matches('question|permission', m.waitingFor));
    case 'queue/snapshot': {
      const q = m.snapshot;
      return q === null || (object(q) && id(q.queueId) && uint(q.version) && (q.reconnect === undefined || typeof q.reconnect === 'boolean') &&
        (!('reread' in q) || (q.reread === true && q.reconnect === true)) && Array.isArray(q.items) &&
        (q.keptStep === undefined || validKeptStep(q, q.items[0])) &&
        (q.keptSteps === undefined || validKeptSteps(q, q.items[0])) &&
        q.items.every(i => object(i) && id(i.itemId) && uint(i.revision) && id(i.state) &&
          (i.failureReason == null || matches('attachment|autoContinue',i.failureReason))) && validBatch(q, q.items));
    }
    case 'askUser/request': return Array.isArray(m.questions) && m.questions.length > 0 &&
      m.questions.every(q => object(q) && id(q.question) && Array.isArray(q.options) && q.options.every(o => object(o) && id(o.label)));
    case 'askUser/answers': return object(m.answers) && Object.values(m.answers).every(value => typeof value === 'string');
    default: return true;
  }
}
/** Check direction, envelope and message body without changing any shared payload. */
export function decode(raw: unknown, direction: 'request' | 'event', bound: Route): Frame {
  if (!object(raw) || !object(raw.route)) throw Error('INVALID_ROUTE');
  const r = raw.route;
  if (!id(r.projectId) || !id(r.subscription) || !matches('main|parallel', r.chatArea)) throw Error('INVALID_ROUTE');
  if (r.projectId !== bound.projectId || r.chatArea !== bound.chatArea || r.subscription !== bound.subscription) throw Error('STALE_VIEW');
  if (r.version !== VERSION) throw Error('UPDATE_REQUIRED');
  const m = raw.message;
  const operations: Record<string, Record<string, string>> = contract[direction];
  if (!object(m) || !id(m.type) || !Object.hasOwn(operations, m.type)) throw Error('UNKNOWN_OPERATION');
  if (!Object.entries(operations[m.type]!).every(([key, rule]) => matches(rule, m[key])) || !validBody(m, bound.projectId)) {
    throw Error('INVALID_MESSAGE');
  }
  if (direction === 'event' ? !uint(raw.seq) || raw.seq === 0 : 'seq' in raw) throw Error('INVALID_MESSAGE');
  if ('initial' in raw && (direction !== 'event' || !uint(raw.initial) || !contract.initial.includes(m.type))) throw Error('INVALID_MESSAGE');
  const needsExecution = m.type === 'user/cancel' || (m.type === 'chat/running' && m.running === true);
  if (needsExecution ? !id(raw.executionId) : 'executionId' in raw) throw Error('INVALID_MESSAGE');
  return raw as unknown as Frame;
}

/** Per-subscription transport metadata. This is not a second queue or transcript. */
export function protocol(route: Route, deliver: (m: Message) => void) {
  let sequence = 0;
  let initial: number | undefined;
  let ready = false;
  let queue: { id: string; version: number; active?: string } | undefined;
  let execution: string | undefined;
  let submitted: Pick<Message, 'queueId' | 'submissionId' | 'draftRevision'> | undefined;
  const questions = new Map<unknown, unknown>();
  const snapshot = new Map<string, Frame>();
  const pending: Frame[] = [];

  /** Only deliver receipts that correspond to a submission from this live view. */
  function apply(frame: Frame) {
    const m = frame.message;
    switch (m.type) {
      case 'queue/snapshot': {
        const q = m.snapshot as { queueId: string; version: number; items: { itemId: string; state: string }[] } | null;
        if (q && queue && q.queueId === queue.id && q.version < queue.version) return;
        const active = q?.items.find(i => i.state === 'running' || i.state === 'dispatching')?.itemId;
        if (q?.queueId !== queue?.id || active !== queue?.active) execution = undefined;
        if (q?.queueId !== queue?.id) submitted = undefined;
        queue = q ? { id: q.queueId, version: q.version, active } : undefined;
        break;
      }
      case 'nativeTodos/snapshot':
        if (!queue || (m.snapshot as NativeTodos).queueId !== queue.id) return;
        break;
      case 'queue/receipt':
        if (!submitted || m.queueId !== queue?.id || m.queueId !== submitted.queueId ||
            m.submissionId !== submitted.submissionId || m.draftRevision !== submitted.draftRevision) return;
        submitted = undefined;
        break;
      case 'chat/running': execution = frame.executionId; break;
      case 'askUser/request': questions.set(m.requestId, m.route); break;
      case 'askUser/closed': questions.delete(m.requestId); break;
    }
    deliver(m);
  }

  return {
    /** Process an ordered Channel, staging interleaved deltas until the initial set is coherent. */
    receive(raw: unknown) {
      const frame = decode(raw, 'event', route);
      if (frame.seq! <= sequence) return;
      const type = frame.message.type;
      if (frame.initial !== undefined) {
        if (ready) return;
        if (initial !== undefined && initial !== frame.initial) throw Error('INCONSISTENT_SNAPSHOT');
        initial = frame.initial;
        snapshot.set(type, frame);
      } else if (!ready) pending.push(frame);
      sequence = frame.seq!;
      if (ready) return apply(frame);
      if (snapshot.size !== contract.initial.length) return;
      ready = true;
      for (const key of contract.initial) apply(snapshot.get(key)!);
      snapshot.clear();
      for (const delta of pending.splice(0)) apply(delta);
    },
    /** A definite host rejection unlocks the matching draft only; no request is replayed. */
    rejectSubmission(request: Message) {
      const { queueId, submissionId, draftRevision } = request;
      apply({ route, message: { type: 'queue/receipt', queueId, submissionId, draftRevision, accepted: false, kind: 'saved' } });
    },
    /** Capture the click-time execution synchronously, before any IPC is queued. */
    request(message: Message): Frame {
      const frame: Frame = { route, message: structuredClone(message) };
      if (message.type === 'user/cancel') {
        if (!execution || message.queueItemId !== queue?.active) throw Error('STALE_EXECUTION');
        frame.executionId = execution;
      }
      decode(frame, 'request', route);
      if (message.type.startsWith('queue/') && message.type !== 'queue/read' && (!queue || message.queueId !== queue.id)) {
        throw Error('QUEUE_CONFLICT');
      }
      if (message.type === 'askUser/answers') {
        if (questions.get(message.requestId) !== message.route) throw Error('STALE_QUESTION');
        questions.delete(message.requestId);
      }
      if (message.type === 'queue/submit') {
        if (submitted) throw Error('SUBMISSION_PENDING');
        const { queueId, submissionId, draftRevision } = message;
        submitted = { queueId, submissionId, draftRevision };
      }
      return frame;
    },
  };
}
