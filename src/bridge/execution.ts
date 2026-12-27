import { readResult, type chatImages } from './chatImages';
import { imageFailure, imageText } from './images';
import { attachmentPort, invalidFile } from './attachments';
import { Channel, invoke } from '@tauri-apps/api/core';
import { validTodos, type NativeTodos, type Message } from '../../packages/chat-protocol/index.ts';
import { translator, type Language, type Label } from '../i18n/index.ts';
import { canRestartCli, type Execution, type Outcome, type RuntimeState } from '../shell/projects';
import { loadArea, storageError, type AreaView, type ModelKey, type ReplyUsage, type RequestView } from './storage';
import { matchesSend, canManageWaiting, reconcileSend, submissionKey, type Receipt, type PendingSend, type SendLedger } from './submissionEvidence';
import { confirmsDisposition, scopedDecisions, keptSteps } from './reviewEvidence';
import { verifiedLeadingKeeps, verifiedPhase } from '../../packages/chat-ui/taskEvidence.js';
import { acceptsTask, keptStep, taskHistory, taskProjection, type TaskMessage, type TaskPart } from './taskProjection';
import type { TaskPhase, HttpReport } from './storage';
import { projectRequests, savedParts, usageSegment, updateRequest } from './requestProjection';

type OpenView = Extract<AreaView, { state: 'open' }>;
/** Window-local recovery hints, not an edit capability. Only the native
 * writer can confirm that a specific revision still belongs to this nonce. */
export type EditLease = {
  id: string;
  revisions: Map<string, { revision: number; inFlight?: 'begin' | 'detach' }>;
  refresh?: () => void;
  forget: () => void;
};

/** The timer ends our wait, never the native operation. All ambiguous outcomes
 * share one identity-bound reader, including late or malformed replies. */
async function submitOnce(input: Record<string, unknown>) {
  let timer: number | undefined;
  try {
    const timeout = new Promise<never>((_, reject) => { timer = window.setTimeout(() => reject('TIMEOUT'), 8000); });
    return await Promise.race([invoke<Receipt>('submit_execution', { input }), timeout]);
  } finally { window.clearTimeout(timer); }
}
type Retry = { state: 'waiting' | 'recovered' | 'gaveUp'; attempt: number; max: number; status: number | null };
type Delta = { type: 'text' | 'thinking'; segment: number; delta: string };
type Event = Delta | { type: 'tool'; segment: number; id: string; name: string; input: unknown }
  | { type: 'credentialHttp'; id: string; report: HttpReport }
  | { type: 'toolResult'; segment: number; id: string; failed: boolean; content: unknown }
  | { type: 'external'; segment: number; id: string; service: string; tool: string; readOnly: boolean; state: 'open' | 'waiting' | 'notRun' | 'unknown' }
  | { type: 'question'; requestId: string; questions: unknown[] }
  | { type: 'permission'; requestId: string; name: string; input: unknown }
  | { type: 'closed'; requestId: string; resolution: string }
  | { type: 'nativeTodos'; snapshot: NativeTodos }
  | { type: 'todoSkipped' }
  | { type: 'cloudFallback' }
  | { type: 'toolsOmitted' }
  | { type: 'relayIssue'; code: string }
  | ({ type: 'retry'; request: string } & Retry)
  | { type: 'request'; request: RequestView } | { type: 'finalParts'; segments: number[] }
  | ({ type: 'usage' } & ReplyUsage)
  | { type: 'compacting' } | { type: 'compacted'; before: number | null; after: number | null }
  | { type: 'taskState'; phase: TaskPhase; elapsedMs?: number; completedAtMs?: number }
  | { type: 'terminal'; outcome: Outcome };
type Activity = NonNullable<RuntimeState['activity']>;
type Packet = { owner: Execution; sequence: number; modelRequestId?: string; activity?: Activity; event: Event };
type Segment = { id: string; kind: string; waiting?: boolean; boundary?: number; executionId?: string; modelRequestId?: string; final?: boolean; text?: string; thinking?: { text: string; complete: boolean };
  tool?: { id: string; name: string; input: unknown; status: string; httpReport?: HttpReport; automaticCredential?: boolean; resultText?: string; isError?: boolean; imageTokens?: string[];
    external?: { service: string; tool: string; readOnly: boolean } } };
const uncertain = '结果不明，请核对。未自动重发。';
const outcomes = { succeeded: '任务已完成', failed: '任务失败', cancelled: '任务已取消', unknown: uncertain } as const;

type Previews = ReturnType<typeof chatImages>;

const searchTool = 'mcp__zonecodeMcp__find_tools';
/** The model may have written the inner arguments as text. */
function wrapped(input: unknown) {
  if (!input || typeof input !== 'object' || !('tool_name' in input)) return input;
  const inner = 'arguments' in input ? input.arguments : {};
  if (typeof inner !== 'string') return inner;
  try { return JSON.parse(inner) as unknown; } catch { return inner; }
}

type FoundCall = { name: string; input: unknown; content: unknown; failed: boolean };
/** The same treatment as a live card, for a call read back from the private session files. */
export function toolDetail({ name, input, content, failed }: FoundCall, status: string, previews?: Previews) {
  const tool = { id: '', name, input: name === 'mcp__zonecodeMcp__call_tool' ? wrapped(input) : input, status } as NonNullable<Segment['tool']>;
  if (content != null) showExternal(tool, content, failed);
  return { name, input: tool.input, resultText: tool.resultText, isError: !!tool.isError,
    imageTokens: previews && content != null && !failed ? readResult(content, previews.read, failed)?.images : undefined };
}

/** The CLI may report a stopped call as rejected. The host's verdict wins over that text. */
function showExternal(tool: NonNullable<Segment['tool']>, content: unknown, failed: boolean) {
  const text = typeof content === 'string' ? content : Array.isArray(content)
    // The CLI adds the path of its own copy behind an image.
    ? content.filter((part, n) => !(content[n - 1]?.type === 'image' && /^\[Image: source: .*\]$/.test(part?.text)))
      .map(part => typeof part?.text === 'string' ? part.text : '').filter(Boolean).join('\n').replace(/^\[Result of an external tool\. [^\n]*\]\n/, '') : ''; // A note for the model only.
  if (tool.status === 'unknown') return;
  if (tool.status === 'not_run') {
    // Only the host's own refusals explain why.
    if (/^(Not run\.|Tool unavailable\.)/.test(text)) { tool.resultText = text; tool.isError = true; }
    return;
  }
  tool.status = failed ? 'failed' : 'success';
  tool.isError = failed;
  tool.resultText = text;
}

function retryText({ state, attempt, max, status }: Retry, language: Language) {
  const t = translator(language);
  if (state === 'recovered') return t('模型服务已恢复，共重试 {n} 次。', { n: attempt });
  if (state === 'gaveUp') return t('已重试 {n} 次，仍未成功。', { n: attempt });
  const reason = status ? t('模型服务返回 HTTP {status}。', { status }) : t('无法连接模型服务。');
  return `${reason} ${t('正在重试（{n}/{max}）…', { n: attempt, max })}`;
}

/** Only native error categories are displayed; never interpolate a provider body or a tool argument. */
function relayReason(code: string, language: Language) {
  const t = translator(language);
  const http = /^ZC_HTTP_([1-5]\d{2})$/.exec(code);
  const labels: Record<string, Label> = {
    ZC_TOOL_UNAVAILABLE: '模型请求了本轮不可用的工具，已阻止调用。',
    ZC_TOOL_ARGUMENTS: '模型返回的工具参数无效，已阻止调用。',
    ZC_WRITE_TARGET: '写入被阻止。请检查文件路径、父目录和项目访问权限。',
    ZC_INVALID_RESPONSE: '模型响应中断或格式无效。',
    ZC_NETWORK: '模型服务连接中断。',
    ZC_TOO_LARGE: '模型响应超出大小限制。',
    ZC_CONFIGURATION: '请检查服务地址、协议和已保存的供应商配置。',
    ZC_UPSTREAM: '模型服务未返回可用的结果。',
  };
  return http ? t('模型服务返回 HTTP {status}。', {status: http[1]!}) : Object.hasOwn(labels, code) ? t(labels[code]!) : '';
}

function relayText(code: string, outcome: 'failed' | 'unknown', language: Language) {
  const reason = relayReason(code, language), t = translator(language);
  return !reason ? t(outcomes[outcome]) : outcome === 'unknown' ? `${reason} ${t(uncertain)}` : reason;
}

// A confirmed skip retires the instruction to review, not the original reason.
function taskNotices(code: string, outcome: 'failed' | 'unknown', language: Language) {
  if (outcome === 'failed') return [{ id:'relay-failed', text:relayText(code, outcome, language) }];
  const reason = relayReason(code, language);
  return [...(reason ? [{ id:'relay-unknown', text:reason }] : []), { id:'review-hint', text:translator(language)(uncertain) }];
}

function displaySegments(row: AreaView['messages'][number], language: Language) {
  if (row.role !== 'assistant') return row.segments;
  return row.segments.map(s => s.id === 'relay-failed' || s.id === 'relay-unknown'
    ? { ...s, text: relayText(s.text, s.id === 'relay-unknown' ? 'unknown' : 'failed', language) } : s);
}

/** Render one native user row. Never interpret pasted prompts, scan task files or
 * open a path from the transcript. Only the original scope may issue previews. */
export function historyRow(row: AreaView['messages'][number], language: Language, view: AreaView, previews: Previews) {
  const { usage, requestTrace, committedItem: _receipt, reviewedAttempt: _reviewed, reviewSuccessor: _successor, clearTail: _tail, clearGaps: _gaps, imageResult: result, ...message } = row;
  if (result && row.role === 'user' && row.id === `image-result-${result.taskId}` && view.state === 'open'
      && view.projectId === result.scope.projectId && view.chatArea === result.scope.chatArea
      && view.queue.queueId === result.scope.queueId && (view.imageContext ?? 0) === result.scope.contextGeneration) {
    const l = (key: string) => imageText(language, key);
    const reason = imageFailure(result.error);
    const summary = `${l('title')} · ${l(result.status)} · ${result.images.length} · ${result.model} · ${result.size}`;
    return { ...message, segments: [
      { id: 'image-status', kind: 'text', text: summary },
      ...(reason ? [{ id: 'image-error', kind: 'text', text: `\n${translator(language)(reason)}` }] : []),
      ...result.images.map(file => {
        const image = { taskId: result.taskId, imageId: file.id };
        return { id: file.id, kind: 'fileRef', filePath: file.relativePath, text: l('open'),
          imageToken: file.format === 'svg' ? undefined : previews.generated(result.scope, image),
          generatedImage: { ...image, scopeId: result.scope.queueId, contextGeneration: result.scope.contextGeneration } };
      }),
    ] };
  }
  const segments = row.outcome ? [{ id: 'body', kind: 'text',
    text: translator(language)(row.outcome === 'unknown' ? '待核对' : outcomes[row.outcome]) }] : displaySegments(row, language);
  return { ...message, segments: row.role === 'assistant' ? savedParts(requestTrace, row.id, segments, usage && usageSegment(usage)) : segments };
}

export function projectHistory(view: AreaView, language: Language, previews: Previews, generation?: number, decision = keptStep(view,generation)) {
  return taskHistory(view, row => historyRow(row, language, view, previews), row => row.segments.flatMap(s =>
    s.id === 'relay-failed' || s.id === 'relay-unknown' ? taskNotices(s.text, s.id === 'relay-unknown' ? 'unknown' : 'failed', language) : []), generation, decision);
}

/** Compare all native identity components. A stale channel cannot change a newer execution in the same area. */
function same(a: Execution | undefined, b: Execution) {
  return !!a && a.projectId === b.projectId && a.chatArea === b.chatArea && a.generation === b.generation && a.executionId === b.executionId;
}

const readDelays = [250, 750, 1500];
type StepPosition = { flowDone: number | null; stepId: string | null };
function stepPosition(row: OpenView['queue']['items'][number]): StepPosition {
  return { flowDone: row.flowDone ?? null, stepId: row.flowStatus?.stepId ?? null };
}
type TurnRef = { owner: Execution; item: string; anchor: string; turn: number; position?: StepPosition };
type ReviewRef = { action:'retryStep'|'review'|'stop'; generation:number; version:number; queueId:string;
  item:OpenView['queue']['items'][number]; executionId:string };
type RecoveryRef = { owner: Execution; turn?: TurnRef; version?:number };
type ReadBack = { generation: number; minimum: number; terminal?: TurnRef; decision?:ReviewRef; recovery?: RecoveryRef; attempts: number;
  reading: boolean; timer?: number; manual: boolean };

/** A native review link exists only on a verified retired checkpoint. Neither
 * a newer queue version nor a matching title proves ownership of the next turn. */
function checkpoint(saved: OpenView, {owner, item, anchor, turn}: TurnRef) {
  const reply = saved.messages.find(r => r.id === `cli-reply-${owner.executionId}` && r.role === 'assistant');
  const trace = reply?.requestTrace, delta = trace?.task;
  if (!delta || trace?.format !== 1 || trace.executionId !== owner.executionId || delta.itemId !== item ||
      delta.queueId !== saved.queue.queueId || delta.anchorId !== anchor ||
      delta.viewRevision !== turn * 1_000_000 + (delta.phase === 'cleared' ? 1_000_000 : 999_999)) return false;
  const head = saved.queue.items[0];
  // RetryStep projects an unknown attempt as paused. Its saved reply is not
  // an independent checkpoint: only the original disposition can retire it.
  // Failed/stopped checkpoints and pauses on a later turn remain distinct.
  if (reply?.reviewedAttempt || (saved.queue.paused === 'manual' && head?.itemId === item && head.displayTurn === turn &&
      head.flowStatus?.reason === 'hold')) return false;
  if (delta.phase !== 'review') return ['succeeded','failed','cancelled','paused','betweenSteps','cleared'].includes(delta.phase);
  const link = reply?.reviewSuccessor;
  return !!saved.queue.paused && head?.state === 'unknown' && head.itemId === item && head.displayAnchor === anchor &&
    link?.format === 1 && link.generation === owner.generation && Number.isSafeInteger(link.turn) &&
    link.turn > turn && link.turn === head.displayTurn && !!link.executionId && link.executionId !== owner.executionId &&
    link.executionId === head.executionId;
}

type HeldTurn = TurnRef & {queueId:string; version:number};
function reviewedElsewhere(saved:OpenView, runtime:RuntimeState, held:HeldTurn) {
  const {owner,item,version,queueId,anchor,turn}=held;
  return owner.projectId===saved.projectId && owner.chatArea===saved.chatArea &&
    confirmsDisposition(saved,runtime,{...owner,itemId:item,queueId,version,anchor,turn,position:held.position});
}

/** A local write may have lost a race. Match the original claim and the
 * actual disposition, not the label of the local button. */
function confirmsReview(saved:OpenView, runtime:RuntimeState, ref:ReviewRef) {
  return confirmsDisposition(saved,runtime,{...ref,itemId:ref.item.itemId,anchor:ref.item.displayAnchor,turn:ref.item.displayTurn});
}

/** A failed read may be retried, never the original terminal action. */
function confirmsTerminal(saved: OpenView, ref: TurnRef) {
  const {owner, item} = ref;
  const sameTurn = saved.queue.items.find(r => r.executionId === owner.executionId);
  if (sameTurn) return sameTurn === saved.queue.items[0] && sameTurn.itemId === item && sameTurn.state === 'unknown' && !!saved.queue.paused;
  if (ref.turn && checkpoint(saved,ref)) return true;
  return saved.messages.some(row => row.role === 'assistant' && row.committedItem === item && row.outcome !== 'unknown' &&
    (row.id === `cli-reply-${owner.executionId}` || row.id === `recovered:${owner.executionId}`));
}

/** A remounted view can have the visible replacement but no old queue row.
 * Use the failed slot's physical identity, never the new PID or title. */
function confirmsRecovery(saved:OpenView, runtime:RuntimeState, ref:RecoveryRef) {
  const {owner,turn}=ref, proof=runtime.retired, q=saved.queue, head=q.items[0];
  if (runtime.recoveryPending || runtime.generation<=owner.generation || runtime.failure || !runtime.executionReady ||
      runtime.conversationId!==q.queueId || runtime.queueVersion!==q.version) return false;
  if (proof) {
    if (runtime.execution || (head && (!q.paused || head.executionId || (head.state!=='waiting' &&
        !(q.paused==='manual' && head.state==='editing' && !head.taskFlow && head.flowDone===undefined && head.revision>0))))) return false;
    if (!same(proof,owner) || proof.queueId!==q.queueId || proof.version!==q.version || !proof.itemId) return false;
    if (turn) return proof.itemId===turn.item && confirmsTerminal(saved,turn);
    const row=saved.messages.find(r=>r.id===`cli-reply-${owner.executionId}`);
    const task=row?.requestTrace?.task;
    const ordinal=task ? (task.viewRevision-999_999)/1_000_000 : 0;
    return Number.isSafeInteger(ordinal) && ordinal>=0 && confirmsTerminal(saved,{
      owner,item:proof.itemId,anchor:task?.anchorId??owner.executionId,turn:ordinal,
    });
  }
  const d=scopedDecisions(saved).find(d=>d.executionId===owner.executionId);
  return !!d && !!ref.version && confirmsDisposition(saved,runtime,{...owner,itemId:turn?.item??d.itemId,
    queueId:q.queueId,version:ref.version,anchor:turn?.anchor,turn:turn?.turn,position:turn?.position});
}

/** Own a single display subscription. Sending, answering and stopping are separate non-retried operations. */
export function executionBridge(view: OpenView, receive: (message: Message) => void, language: () => Language,
  selection: (workflow: boolean) => (ModelKey & { revision: string }) | undefined, files: Map<string, File>,
  pick: (done: (files: File[]) => void) => void, previews: Previews, initialGeneration: number | undefined,
  lease: EditLease, sends: SendLedger) {
  const { projectId, chatArea } = view;
  const mount = Symbol(), sendKey = submissionKey(view);
  let waiting = sends.get(sendKey);
  let sendRead = false, sendAgain = false, manualRead = false;
  let checked = '';
  let live = true, submitting = false, stopping = false;
  // A transport error belongs to this reader and, for a stop, this physical
  // turn. Losing the conversation instead revokes the entire mount for good.
  let transport: { minimum: number; turn?: HeldTurn } | undefined;
  let missedPrompt = false;
  let runtime: RuntimeState | undefined;
  let active: Execution | undefined;
  // Subscription loss is local to this mount and physical execution. It must
  // never release a native review, pending submission or process failure.
  let disconnected = false;
  let reconnect: false | 'watch' | 'read' = false;
  // Uncertain submissions/stops, a native review, and local read errors are
  // independent barriers. A good read must never clear an unrelated decision.
  let nativeHold: string | undefined;
  // Keep the old owner through a failed retry and through the next handshake.
  // Neither a newer PID nor a visible but unsynced queue can retire this hold.
  let heldTurn: HeldTurn | undefined;
  const reviewed = new Set<string>();
  let reviewing: ReviewRef | undefined;
  let resuming = false;
  function releaseReview(executionId:string) {
    reviewed.add(executionId);
    if (nativeHold===executionId) nativeHold=undefined;
    if (heldTurn?.owner.executionId===executionId) heldTurn=undefined;
  }
  let readBack: ReadBack | undefined;
  let readEpoch = 0;
  function cancelReadBack() {
    readEpoch++;
    window.clearTimeout(readBack?.timer);
    readBack = undefined;
  }
  function awaitingRead() { return !!readBack && (readBack.attempts > 0 || !!readBack.decision || !!readBack.recovery); }
  let observer: { snapshot: (saved: OpenView) => boolean; retry: () => void; hold: () => void; replay: () => void; dispose: () => void } | undefined;
  function retire() {
    observer?.dispose(); observer = undefined;
    disconnected = reconnect = false;
    active = undefined; itemId = undefined; activity = pendingActivity = undefined;
    stopping = missedPrompt = false;
    closeControls();
    receive({ type:'chat/running', running:false });
  }
  let itemId: string | undefined;
  let queue = view.queue;
  let queuePending = view.queuePending === true;
  // A new runtime does not own an older unresolved claim. Reconstruct only
  // the original hold, never an execution subscription, from its native proof.
  function bindHeldHead() {
    const head=queue.items[0];
    if (!runtime || !queue.paused || head?.state!=='unknown' || !head.executionId ||
        reviewed.has(head.executionId) || heldTurn?.owner.executionId===head.executionId) return;
    const owner=runtime.execution;
    const generation=head.claimGeneration ?? (owner?.executionId===head.executionId && owner.projectId===projectId &&
      owner.chatArea===chatArea && owner.generation===runtime.generation ? owner.generation : undefined);
    if (!generation || !Number.isSafeInteger(generation) || generation<1 || generation>runtime.generation) return;
    nativeHold=head.executionId;
    heldTurn={owner:{projectId,chatArea,generation,executionId:nativeHold},item:head.itemId,
      anchor:head.displayAnchor??nativeHold,turn:head.displayTurn??0,
      queueId:queue.queueId,version:queue.version,position:stepPosition(head)};
  }
  // A lost Begin acknowledgement is not an edit lease. Re-read only with
  // this window's nonce and require the original item and expected revision.
  const {id:editorId, revisions:pendingEdits} = lease;
  function refreshLease() {
    if (live && !queuePending && !runtime?.recoveryPending) void refresh().catch(review);
  }
  lease.refresh = refreshLease;
  function pendingSnapshot(saved:OpenView) {
    if (!saved.queuePending) return false;
    queuePending = true;
    // The native pending view contains the last confirmed baseline. A first
    // claim can fail after the append was confirmed but before our first read.
    // Show only that waiting row, never grant a lease, follow it or accept a receipt.
    const baseline=saved.queue, head=baseline.items[0];
    if (waiting && !waiting.command && !active && !nativeHold && queue.items.length===0 &&
        queue.version===waiting.before && baseline.queueId===waiting.queueId &&
        Number.isSafeInteger(baseline.version) && baseline.version===waiting.before+1 &&
        baseline.items.length===1 && head?.state==='waiting' && !head.executionId && !head.claimGeneration &&
        !baseline.paused) queue=baseline;
    showQueue();
    return true;
  }
  // Display only. A retained step is not a skip, and a missing row alone is not a review.
  function skippedTasks(saved: OpenView) {
    const liveItems = new Set(saved.queue.items.map(i => i.itemId));
    return scopedDecisions(saved).filter(d => d.action !== 'retryStep' && !liveItems.has(d.itemId))
      .map(({ itemId, executionId }) => ({ itemId, executionId }));
  }
  let skipped = skippedTasks(view);
  let kept = keptStep(view,initialGeneration);
  let links=keptSteps(view,initialGeneration);
  let keptQueue = queue;
  function phaseEvidence() {
    const generation=runtime?.generation;
    if (queuePending || !generation || keptQueue!==queue) return {generation};
    return {generation, skipped, keptStep:kept?.generation===generation ? kept : undefined,
      keptSteps:links?.every(k=>k.generation<=generation) ? links : undefined};
  }
  let contextGeneration = view.imageContext ?? 0;
  let todoRevision = 0, todoRebuild = 0;
  function showTodos(snapshot?: NativeTodos) {
    if (!live || !validTodos(snapshot, projectId) || snapshot.queueId !== queue.queueId || snapshot.contextGeneration !== contextGeneration) return;
    const rebuild = snapshot.rebuild ?? 0;
    if (rebuild < todoRebuild || (rebuild === todoRebuild && snapshot.revision <= todoRevision)) return;
    todoRebuild = rebuild;
    todoRevision = snapshot.revision;
    receive({type:'nativeTodos/snapshot', snapshot});
  }
  let activity: Activity | undefined;
  let pendingActivity: Activity | undefined;
  // Packet sequence and queue version are independent of these two clocks.
  function bound(a: Activity) {
    const head = queue.items[0];
    return a.projectId === projectId && a.chatArea === chatArea && a.queueId === queue.queueId &&
      a.generation === runtime?.generation && a.itemId === head?.itemId && a.executionId === head.executionId &&
      (head.state === 'dispatching' || head.state === 'running') && (!active || same(active, a)) &&
      (!seen.has(a.executionId) || active?.executionId === a.executionId);
  }
  function acceptActivity(a?: Activity, publish = true) {
    if (!a || !bound(a) || !Number.isSafeInteger(a.activitySeq) || a.activitySeq < 0 ||
        !Number.isSafeInteger(a.clockRevision) || a.clockRevision < 0 || !Number.isSafeInteger(a.elapsedMs) || a.elapsedMs < 0 ||
        typeof a.counting !== 'boolean' || (a.activitySeq === 0 ? a.lastModelResponseAtMs !== undefined :
          !Number.isSafeInteger(a.lastModelResponseAtMs) || a.lastModelResponseAtMs! < 0 || a.lastModelResponseAtMs! > 8_640_000_000_000_000)) return;
    const old = activity && same(activity,a) ? activity : undefined;
    if (old && (a.activitySeq < old.activitySeq || a.clockRevision < old.clockRevision ||
      (a.activitySeq === old.activitySeq && (a.clockRevision === old.clockRevision || a.lastModelResponseAtMs !== old.lastModelResponseAtMs)))) return;
    activity = a;
    if (!publish || (!a.activitySeq && !a.clockRevision)) return;
    if (old && old.clockRevision === a.clockRevision && old.lastModelResponseAtMs != null && a.lastModelResponseAtMs != null &&
        Math.floor(old.lastModelResponseAtMs / 1000) === Math.floor(a.lastModelResponseAtMs / 1000)) return;
    receive({ ...a, type: 'queue/activity' });
  }
  const editing = new Map<string, number>();
  const { rows: initialRows, tasks } = projectHistory(view, language(), previews, initialGeneration);
  const painted = new Map(initialRows.map(row => [row.id, tasks.get(row.id)?.taskView.viewRevision ?? 0]));
  const phaseVersions = new Map(Array.from(tasks.keys(), id => [id,queue.version]));
  function publishTask(message: TaskMessage, historyOnly = false) {
    const previous = painted.get(message.id);
    const cached = tasks.get(message.id);
    const {phaseVersion,phaseLink,phase} = message.taskView;
    const transition = cached && historyOnly && message.pending===false && phaseVersion !== undefined &&
      !cached.segments.some(p=>p.final) && !message.segments.some(p=>p.final) &&
      phaseVersion > (phaseVersions.get(message.id) ?? 0) && verifiedPhase(cached.taskView,message.taskView,{...queue,...phaseEvidence()});
    if (previous !== undefined && previous > message.taskView.viewRevision) {
      if (!transition || !cached || cached.pending) return;
      // Keep the mounted revision and payload. Send the original, lower
      // revision to the panel so it can independently verify the decision.
      tasks.set(message.id,{...cached,pending:false,taskView:{...cached.taskView,phase,phaseVersion}});
      phaseVersions.set(message.id,queue.version);
      receive({type:'message/patch',...message,segments:[],historyOnly:true});
      return;
    }
    if (cached && !acceptsTask(cached,message,historyOnly)) return;
    if (cached && previous === message.taskView.viewRevision) {
      // A phase-only update must not replace live payloads or raster tokens.
      let next = transition ? {...cached,pending:false,taskView:{...cached.taskView,phase,phaseVersion,...(phaseLink ? {phaseLink} : {})}} : cached;
      for (const p of message.segments) {
        if (p.kind !== 'usage' || !p.modelRequestId || !p.usageRevision) continue;
        const owns = (s:TaskPart)=>s.executionId===p.executionId && s.modelRequestId===p.modelRequestId;
        const i = next.segments.findIndex(s=>s.kind==='usage' && owns(s));
        let last = next.segments.length - 1;
        while (last >= 0 && !owns(next.segments[last]!)) last--;
        if (last < 0 || (i >= 0 && (next.segments[i]!.usageRevision ?? 0) >= p.usageRevision)) continue;
        if (next.segments===cached.segments) next={...next,segments:[...cached.segments]};
        if (i >= 0) next.segments[i]={...next.segments[i]!,usage:p.usage,usageRevision:p.usageRevision,
          completedAtMs:next.segments[i]!.completedAtMs ?? p.completedAtMs,elapsedMs:next.segments[i]!.elapsedMs ?? p.elapsedMs};
        else next.segments.splice(last+1,0,{...p,final:next.segments.some(s=>owns(s)&&s.final)});
      }
      if (next===cached) return;
      tasks.set(message.id,next);
      if (transition) phaseVersions.set(message.id,queue.version);
      receive({type:'message/patch', ...next, historyOnly:true});
      return;
    }
    phaseVersions.set(message.id,queue.version);
    tasks.set(message.id, message);
    painted.set(message.id, message.taskView.viewRevision);
    if (previous === undefined) receive({type:'message/append', message});
    else receive({type:'message/patch', ...message, historyOnly});
  }
  const seen = new Set<string>();
  const controls = new Map<string, { id: string; permission: boolean; busy: boolean }>();
  /** End every prompt owned by a retired stream, including any queued behind the visible dialog. */
  function closeControls() {
    for (const requestId of controls.keys()) receive({ type: 'askUser/closed', requestId });
    controls.clear();
  }
  const t = (key: Label) => translator(language())(key);
  /** Common authority for the composer, projected actions and actual writes.
   * A failed slot can still expose its confirmed head for explicit review. */
  function available() {
    return live && !!runtime && confirmedGeneration === runtime.generation &&
      !stopping && !transport && !queuePending && !runtime.recoveryPending &&
      !reviewing && !disconnected && !awaitingRead() && (runtime.queueVersion ?? 0) <= queue.version &&
      (!runtime.conversationId || runtime.conversationId === queue.queueId);
  }
  /** File callbacks must not outlive the displayed generation or grant write access in read-only mode. */
  function owner(recoverItem?: string) {
    if (!available() || !runtime?.executionReady || runtime.failure || nativeHold || queue.items[0]?.state === 'unknown') return;
    if (waiting && (!recoverItem || waiting.itemId!==recoverItem || confirmed.queue!==queue || !canManageWaiting(waiting,confirmed,runtime) ||
        manualRead || sendRead || checked!==`${runtime.generation}:${queue.version}`)) return;
    return { projectId, chatArea, generation: runtime.generation, queueId: queue.queueId };
  }
  const attachments = attachmentPort(files, pick, receive, owner, () => queue, id => editing.has(id), () => t('粘贴图片'));
  /** The shared renderer receives only acknowledgements matching its own pending draft. */
  function receipt(m: Message, accepted: boolean, kind: 'saved' | 'written' = 'saved') {
    receive({ type: 'queue/receipt', kind, accepted, queueId: m.queueId, draftRevision: m.draftRevision, submissionId: m.submissionId });
  }
  function warnOnce(p:PendingSend) {
    if (p.warned || !live || p!==waiting) return;
    p.warned=true;
    receive({type:'toast',level:'warn',text:t(uncertain)});
  }
  function settleSend(p:PendingSend, disposition:'release'|'accept'|'reject') {
    if (!live || sends.get(sendKey)!==p) return;
    sends.delete(sendKey);
    waiting=undefined; manualRead=false; checked='';
    if (!p.manual && p.mount===mount) {
      const {queueId,submissionId,draftRevision}=p;
      if (disposition==='release') receive({type:'execution/releaseDraft',queueId,submissionId,draftRevision});
      else receipt({type:'queue/submit',queueId,submissionId,draftRevision},disposition==='accept',p.command?'written':'saved');
    }
    showQueue();
  }
  let confirmed=view, confirmedGeneration=initialGeneration;
  // A plain miss and a recovered paused head need an equal-version poll.
  // Queue rows don't carry submission IDs. With several rows or a live /
  // settled turn, look up the original ID now: it may prove a tail or result.
  let deferred: { send: PendingSend; key: string; result: Receipt | null } | undefined;
  function waitingForPoll(next: RuntimeState) {
    const p = waiting;
    if (!p || next.generation <= p.generation || next.queueVersion === queue.version) return false;
    if (deferred?.send === p && deferred.key === `${next.generation}:${queue.version}`) return true;
    const head = queue.items[0];
    if (head?.state === 'waiting' && head.taskFlow && p.workflow &&
        (queue.paused === 'stopped' || queue.paused === 'noProgress')) return true;
    if (p.execution || (p.itemId && p.itemId !== head?.itemId)) return false;
    if (queue.items.length > 1 || (head && head.state !== 'waiting')) return false;
    if (confirmed.messages.some(row => row.committedItem && (!p.itemId || row.committedItem === p.itemId))) return false;
    return !head || ['manual','attachment','failed','restarted'].includes(queue.paused ?? '');
  }

  function applyLookup(p: PendingSend, result: Receipt | null | undefined, current: RuntimeState) {
    // Reconcile even an early positive: a matching index proves existence in
    // the window ledger, not permission to manage this head before catch-up.
    const outcome = result === undefined ? undefined : reconcileSend(p, result, confirmed, current);
    if (!outcome && current.generation > p.generation && current.queueVersion !== queue.version &&
        (result === null || (result && result.disposition === 'waiting' && result.execution === null &&
          result.kind === 'saved' && result.observedVersion === queue.version && result.version <= queue.version &&
          result.itemId === queue.items[0]?.itemId && matchesSend(p,result,current.generation)))) {
      // Only this mount may reuse the answer. Do not publish a checked key
      // until the corresponding poll arrives, even across a manual refresh.
      deferred = {send:p, key:checked, result};
      checked = '';
      manualRead = !Number.isSafeInteger(current.queueVersion) || current.queueVersion! < 1;
      return;
    }
    if (outcome === 'release' || outcome === 'accept') {
      settleSend(p, outcome);
      const head = queue.items[0];
      if (head?.executionId && (head.state === 'running' || head.state === 'dispatching')) {
        follow({projectId, chatArea, generation:current.generation, executionId:head.executionId}, head.itemId, head.text);
      }
    } else {
      manualRead = !outcome || !!(p.command && result?.disposition === 'active');
      if (manualRead) warnOnce(p);
    }
  }
  // Coalesce by the pair of confirmed snapshot and runtime generation. A
  // failed lookup is not retried on the process timer. A human may re-read.
  async function checkSend() {
    const p=waiting, saved=confirmed, generation=runtime?.generation;
    if (!available() || !p || sends.get(sendKey)!==p || !generation || !runtime?.executionReady ||
        runtime.failure || saved.queue!==queue || confirmedGeneration!==generation) return;
    // A remounted queue can arrive before the matching runtime poll. The
    // previous generation cannot query a queue already claimed by its successor.
    if (generation<p.generation || (saved.queue.items[0]?.claimGeneration ?? 0)>generation) {
      manualRead=true;
      showQueue();
      return;
    }
    const key=`${generation}:${queue.version}`;
    if (deferred && (deferred.send !== p || deferred.key !== key)) deferred = undefined;
    if (checked === key) return;
    if (waitingForPoll(runtime)) {
      // A missing version might never catch up. Do not consume a lookup or
      // infer absence, but keep the explicit read route available.
      const unavailable = !Number.isSafeInteger(runtime.queueVersion) || runtime.queueVersion! < 1;
      if (manualRead !== unavailable) { manualRead = unavailable; showQueue(); }
      return;
    }
    if (deferred) {
      const {result} = deferred;
      deferred = undefined;
      checked = key;
      applyLookup(p, result, runtime);
      if (waiting === p) showQueue();
      return;
    }
    if (sendRead) { sendAgain=true; return; }
    checked=key; sendRead=true;
    if (manualRead) { manualRead=false; showQueue(); }
    let timer:number|undefined;
    try {
      const target={projectId,chatArea,generation,queueId:p.queueId};
      // null is a successful negative lookup. Timeout, rejection and a missing
      // IPC payload are inconclusive; only a human re-read can retry this pair.
      const timeout=new Promise<undefined>(resolve=>{timer=window.setTimeout(()=>resolve(undefined),5000);});
      const result=await Promise.race([invoke<Receipt|null>('lookup_submission',{target,submissionId:p.submissionId}).catch(()=>undefined),timeout]);
      if (!live || waiting!==p || sends.get(sendKey)!==p) return;
      if (checked!==key || !available() || runtime.generation!==generation || runtime.failure || !runtime.executionReady ||
          queue.version!==saved.queue.version || confirmedGeneration!==generation) {
        checked=''; sendAgain=true; return;
      }
      applyLookup(p, result, runtime);
    } finally {
      window.clearTimeout(timer); sendRead=false;
      if (sendAgain) {sendAgain=false; void checkSend();}
      if (live && waiting===p) showQueue();
    }
  }
  function uncertainSend(p:PendingSend) {
    if (!live || sends.get(sendKey)!==p) return;
    waiting=p; warnOnce(p); showQueue();
    if (!runtime?.failure && !runtime?.recoveryPending && !queuePending) void refresh().catch(review);
  }
  /** Only a read started after this fault may resolve it. Do not retire the
   * channel: the actual terminal can still arrive before the manual read. */
  function review() {
    if (!live || transport) return;
    const head = queue.items[0];
    const turn = active && itemId && head ? {owner:active, item:itemId, anchor:head.displayAnchor ?? active.executionId,
      turn:head.displayTurn ?? 0, position:stepPosition(head), queueId:queue.queueId, version:queue.version} : undefined;
    transport = {minimum:Math.max(queue.version, runtime?.queueVersion ?? 0), turn};
    readEpoch++;
    if (readBack?.reading) readBack={...readBack, reading:false, manual:true};
    if (sendRead) checked='';
    missedPrompt ||= controls.size > 0;
    closeControls();
    showQueue();
    receive({ type: 'toast', level: 'warn', text: t(uncertain) });
  }
  function matchesTransport(saved: OpenView) {
    const q = saved.queue, head = q.items[0];
    // A failed read can overlap a live channel even without a failed stop.
    // An execution ID cannot move to another item or generation.
    const owner = transport?.turn?.owner ?? active;
    const item = transport?.turn?.item ?? itemId;
    if (owner && head?.executionId === owner.executionId &&
        (head.itemId !== item || (head.claimGeneration != null && head.claimGeneration !== owner.generation) ||
         !['running','dispatching','unknown'].includes(head.state) || (head.state === 'unknown' && !q.paused))) return false;
    if (!transport) return true;
    const {turn, minimum} = transport;
    if (!runtime || runtime.recoveryPending || q.version < Math.max(minimum, runtime.queueVersion ?? 0) ||
        (runtime.conversationId && runtime.conversationId !== q.queueId)) return false;
    if (!turn || !owner) return true;
    if (head?.executionId === owner.executionId) {
      if (head.state === 'unknown') return true;
      if (runtime.queueVersion === q.version && runtime.execution && !same(runtime.execution,owner)) return false;
      return same(active,owner) && runtime.generation === owner.generation && !runtime.failure && !!runtime.executionReady;
    }
    // A different or missing head alone cannot settle the old attempt.
    return confirmsTerminal(saved,turn) || reviewedElsewhere(saved,runtime,turn);
  }
  function canResolveSend() {
    if (!waiting) return true;
    const h=queue.items[0];
    // A failed native owner can still require an independent review. Never
    // grant a new dispatch or a waiting-item edit based on an input lock.
    if (h?.state==='unknown' && runtime?.failure) return true;
    if (!runtime || !h || manualRead || sendRead || checked!==`${runtime.generation}:${queue.version}`) return false;
    if (h.state==='unknown') return !!h.executionId && waiting.itemId===h.itemId && waiting.execution?.executionId===h.executionId;
    return h.state==='waiting' && !!owner(h.itemId);
  }
  function canManageQueue() {
    if (!available() || !runtime || !canResolveSend()) return false;
    const head = queue.items[0];
    if (head?.state === 'unknown') return !!queue.paused && !!head.executionId &&
      (!nativeHold || nativeHold === head.executionId) && (!!runtime.executionReady || !!runtime.cwd);
    return !nativeHold && !runtime.failure && !!runtime.executionReady;
  }
  // A stopped child can only be reviewed. Never turn a direct command, a
  // background image or a maintenance step into an ordinary continuation.
  function canForceContinue() {
    const head = queue.items[0];
    return head?.state === 'unknown' && !head.directOnly && !head.imageTaskId && !head.autoCompacting &&
      head.flowDone === undefined && !head.taskFlow && !active && !submitting && !waiting && !controls.size &&
      !!runtime?.executionReady && !runtime.failure && !runtime.contextLost;
  }
  /** The webview only projects committed rows. Edit rights are local to this document, not transferable by snapshots. */
  function showQueue() {
    const flow = queue.items.find(item => item.flowDone !== undefined);
    if (menu && (!matchesFlow(menu, flow) || !owner(menu.id))) {
      // Invalidate, never retarget an open dialog to a new queue or generation.
      const prior = menu;
      menu = undefined;
      receive({ ...prior.prompt, canClear: false, canContinue: false });
    }
    const done = flow?.flowDone ?? 0;
    const legacy = flow && !flow.taskFlow ? { tasks: flow.text.split(/\r?\n/).map((title, i) => ({
      title, id: `${flow.itemId}:${i}`, status: i < done ? 'completed' : i === done && !flow.autoCompacting &&
        (flow.state === 'running' || flow.state === 'dispatching') ? 'in_progress' : 'pending',
    })) } : undefined;
    const workflow = flow?.plan ?? legacy;
    const paused = flow === queue.items[0] ? queue.paused : null;
    const cc = flow?.taskFlow && flow.flowStatus;
    const status = cc && { stepId: cc.stepId, reason: cc.reason, retriesUsed: cc.retriesUsed, requiresReview: cc.requiresReview,
      ...(!paused && cc.remainingMs !== undefined ? { remainingMs: cc.remainingMs } : {}) };
    receive({ type: 'taskFlow/status', snapshot: workflow && flow ? { workflow, itemId: flow.itemId, queueId: queue.queueId,
      revision: flow.revision, version: queue.version, completed: done, paused, ...(status ? { continuation: status } : {}) } : null });
    receive({ type: 'tokenBudget/usage', used: runtime?.contextTokens, limit: runtime?.contextLimit,
      threshold: runtime?.compactAt, source: 'estimated', available: runtime?.contextTokens != null,
      canCompact: !!owner() && !queue.paused && !queue.items.length && runtime?.status === 'idle' && !active && !submitting });
    const head = queue.items[0];
    const unknown = head?.state === 'unknown' && !!queue.paused;
    const canManage = canManageQueue();
    const items = queue.items.map(item => ({ ...item, editableHere: item.state === 'editing' && editing.get(item.itemId) === item.revision }));
    if (activity && !bound(activity)) activity = undefined;
    acceptActivity(queue.activity, false);
    acceptActivity(pendingActivity, false);
    pendingActivity = undefined;
    if (runtime?.status === 'running' && runtime.execution && same(runtime.activity, runtime.execution)) acceptActivity(runtime.activity, false);
    const reread = live && !runtime?.recoveryPending && (disconnected ? reconnect === 'read' : readBack ? readBack.manual :
      !!transport || (manualRead && !queuePending && !runtime?.failure));
    receive({ type: 'execution/input', enabled: !!owner(), submissionPending:!!waiting });
    receive({ type: 'queue/snapshot', snapshot: { ...queue, items, canManage,
      reconnect: reconnect === 'watch' || reread, ...(reread ? {reread:true} : {}), ...phaseEvidence(), activity,
      attachmentReason: queue.paused === 'attachment' ? t('附件缺失或损坏。请换图、移除附件或移除任务后再继续。') : undefined,
      retryStep: unknown && (head.flowDone !== undefined || head.autoCompacting) ? t('已核对，保留当前步骤') : undefined,
      canForceContinue: canManage && canForceContinue(),
      reviewOnly: unknown && !runtime?.executionReady,
      canRestartCli: live && !!queue.paused && !unknown && !active && canRestartCli(runtime) &&
        runtime?.conversationId === queue.queueId && runtime.queueVersion === queue.version,
      unknownId: unknown && canManage ? head.executionId : undefined } });
  }
  /** A failed read is not a failed submission. Keep one identity-bound reader
   * after the watch retires. Only this reader may clear its own temporary hold. */
  function retryRead(job: ReadBack) {
    if (!live || readBack !== job || job.generation !== runtime?.generation) return;
    const delay = readDelays[job.attempts++];
    if (delay === undefined) job.manual = true;
    else job.timer = window.setTimeout(() => {
      job.timer = undefined;
      void readStatus(job);
    }, delay);
    if (job.attempts === 1 || job.manual) showQueue();
  }
  async function readStatus(job: ReadBack) {
    if (readBack !== job || job.reading || job.timer !== undefined || !live || job.generation !== runtime?.generation) return;
    const epoch = ++readEpoch;
    job.reading = true;
    job.manual = false;
    if (awaitingRead()) showQueue();
    let saved: AreaView | undefined;
    try { saved = await loadArea({projectId, chatArea}, false, false, editorId); }
    catch { /* The retry budget below applies only to this read. */ }
    finally { job.reading = false; }
    if (!live || epoch !== readEpoch || readBack !== job || job.generation !== runtime?.generation) return;
    if (saved?.state==='open' && saved.queue.queueId===queue.queueId && pendingSnapshot(saved)) {
      if (!runtime.recoveryPending) { job.manual=true; showQueue(); }
      return;
    }
    const minimum = Math.max(queue.version, job.minimum, runtime.queueVersion ?? 0);
    if (saved?.state !== 'open' || saved.queue.queueId !== queue.queueId || !Number.isSafeInteger(saved.queue.version) ||
        saved.queue.version < minimum || !matchesTransport(saved) || (job.terminal && job.attempts > 0 && !confirmsTerminal(saved, job.terminal) &&
          !(heldTurn && same(heldTurn.owner,job.terminal.owner) && reviewedElsewhere(saved,runtime,heldTurn)))) {
      retryRead(job);
      return;
    }
    if (job.decision) {
      const ref=job.decision, head=saved.queue.items[0];
      if (!disconnected && confirmsReview(saved,runtime,ref)) {
        releaseReview(ref.executionId);
      } else if (head?.state!=='unknown' || head.itemId!==ref.item.itemId || head.executionId!==ref.executionId || !saved.queue.paused) {
        retryRead(job);return;
      } else receive({type:'toast',level:'warn',text:t('队列已变化，请核对最新内容。')});
    }
    if (job.recovery) {
      const ref=job.recovery, head=saved.queue.items[0];
      const stillHeld=head?.state==='unknown' && head.executionId===ref.owner.executionId &&
        (!ref.turn || head.itemId===ref.turn.item) && saved.queue.paused;
      if (!stillHeld) {
        if (!confirmsRecovery(saved,runtime,ref)) { retryRead(job); return; }
        releaseReview(ref.owner.executionId);
      }
    }
    // A recovered slot must never relabel the original generation.
    readBack = undefined;
    applySnapshot(saved,job);
  }
  function afterTerminal(ref: TurnRef) {
    cancelReadBack();
    const job: ReadBack = {generation: ref.owner.generation, minimum: queue.version, terminal: ref,
      attempts: 0, reading: false, manual: false};
    readBack = job;
    void readStatus(job);
  }
  /** Reconcile fast turns without repeating a queue mutation or reattaching a retired watch. */
  async function refresh() {
    const generation = runtime?.generation;
    if (!live || !generation || readBack) return;
    const epoch = ++readEpoch;
    const watching = observer;
    let snapshot: AreaView;
    try {
      snapshot = await loadArea({ projectId, chatArea }, false, false, editorId);
      // Do not leave the previous generation or a pending submission
      // waiting for a version bump that might never come.
      if (snapshot.state !== 'open' || snapshot.queue.queueId !== queue.queueId ||
          !Number.isSafeInteger(snapshot.queue.version) || snapshot.queue.version < queue.version ||
          (!snapshot.queuePending && (snapshot.queue.version < (runtime?.queueVersion ?? 0) || !matchesTransport(snapshot)))) {
        throw new Error('Stale queue snapshot');
      }
    } catch {
      if (!live || epoch !== readEpoch || watching !== observer || generation !== runtime?.generation) return;
      // A failed queue read is not a lost event channel. Preserve the live
      // observer, including its terminal and any outstanding questions.
      if (transport || disconnected) { showQueue(); return; }
      readBack = {generation, minimum: Math.max(queue.version, runtime.queueVersion ?? 0), attempts: 0, reading: false, manual: false};
      retryRead(readBack);
      return;
    }
    if (!live || epoch !== readEpoch || watching !== observer || generation !== runtime?.generation) return;
    applySnapshot(snapshot);
  }
  function applySnapshot(snapshot: OpenView, reader?: ReadBack) {
    const generation = runtime?.generation;
    if (!live || !generation || !runtime || snapshot.queue.queueId !== queue.queueId || !Number.isSafeInteger(snapshot.queue.version) || snapshot.queue.version < queue.version) return;
    if (pendingSnapshot(snapshot) || !matchesTransport(snapshot) ||
        (queuePending && (runtime.recoveryPending || snapshot.queue.version < (runtime.queueVersion ?? 0)))) return;
    if ((runtime.failure || runtime.recoveryPending) && snapshot.queue.version > (runtime.queueVersion ?? queue.version) &&
        snapshot.messages.some(m=>['succeeded','cleared'].includes(m.requestTrace?.task?.phase??'') || m.requestTrace?.finalSegments?.length)) return;
    const head = snapshot.queue.items[0];
    if (active && (disconnected || head?.executionId !== active.executionId || head.state === 'unknown')) {
      if (!observer?.snapshot(snapshot)) return;
    }
    const held = heldTurn;
    if (held && nativeHold===held.owner.executionId && !reviewing) {
      if (head?.state==='unknown' && head.executionId===nativeHold && head.itemId===held.item && snapshot.queue.paused) {
        held.version=Math.max(held.version,snapshot.queue.version);
        held.position ??= stepPosition(head);
      } else if (reviewedElsewhere(snapshot,runtime,held)) {
        releaseReview(held.owner.executionId);
      } else if (head?.state!=='unknown' && !runtime.recoveryPending && !runtime.failure) {
        // Preserve the last confirmed view, including the draft. Missing or
        // conflicting evidence gets the same bounded reader as a lost reply.
        readBack=reader ?? {generation,minimum:snapshot.queue.version,attempts:0,reading:false,manual:false};
        retryRead(readBack);
        return;
      }
    }
    if (transport) {
      transport=undefined;
      if (stopping && active) receive({ type:'execution/settled', compacting:false });
      stopping=false;
    }
    queuePending=false;
    confirmed=snapshot;
    confirmedGeneration=generation;
    queue = snapshot.queue;
    if (missedPrompt && active && !stopping) {
      missedPrompt=false;
      observer?.replay();
    }
    void checkSend();
    for (const [id, hint] of pendingEdits) {
      if (hint.inFlight === 'detach') continue;
      const row = queue.items.find(i => i.itemId === id);
      if (row?.state === 'editing' && row.revision === hint.revision && row.editableHere === true) {
        editing.set(id, hint.revision);
      } else if (hint.inFlight) continue; // A read may precede the native Begin.
      pendingEdits.delete(id);
    }
    for (const [id, revision] of editing) if (!queue.items.some(i => i.itemId === id && i.state === 'editing' && i.revision === revision)) {
      editing.delete(id); attachments.release(id);
    }
    bindHeldHead();
    skipped = skippedTasks(snapshot);
    links=keptSteps(snapshot,generation);
    kept = keptStep(snapshot,generation);
    keptQueue = queue;
    // A run of missing replies starting at the anchor has no predecessor
    // patch. Both caches can verify this complete chain on the queue itself.
    if (head && links?.[0]?.turn===1) {
      const id=`cli-reply-${head.displayAnchor}`, message=tasks.get(id);
      if (message && queue.version > (phaseVersions.get(id) ?? 0) && verifiedLeadingKeeps(message,{...queue,...phaseEvidence()})) {
        tasks.set(id,{...message,taskView:{...message.taskView,phase:'paused',phaseVersion:queue.version}});
        phaseVersions.set(id,queue.version);
      }
    }
    // The panel verifies phase-only updates against its last accepted head.
    showQueue();
    showTodos(snapshot.nativeTodos);
    const restored = projectHistory(snapshot, language(), previews, generation, kept);
    for (const row of restored.rows) {
      const task = restored.tasks.get(row.id);
      if (task) {
        // An uncommitted transcript can become visible between append and settlement.
        if (!active || !task.taskView.executionAliases.includes(active.executionId)) publishTask(task, true);
        continue;
      }
      if (painted.has(row.id) || (row.id.startsWith('recovered:') && seen.has(row.id.slice(10)))) continue;
      painted.set(row.id, 0);
      receive({ type: 'message/append', message: row });
    }
    if (head?.executionId && (head.state === 'running' || head.state === 'dispatching')) {
      follow({ projectId, chatArea, generation, executionId: head.executionId }, head.itemId, head.text);
    }
  }
  /** Reload the authoritative version on conflict as well as success. Never replay the mutation. */
  async function change(m: Message) {
    if (!runtime || !canManageQueue() || m.queueId !== queue.queueId ||
        (m.type !== 'queue/edit' && m.version !== queue.version)) return;
    const target = { projectId, chatArea, generation: runtime.generation, queueId: queue.queueId };
    const id = String(m.itemId);
    let change: Record<string, unknown>;
    if (m.type === 'taskFlow/resume') {
      change = { action: 'resumeFlow', itemId: m.itemId, revision: m.revision, version: m.version, stepId: m.stepId };
    } else if (m.type === 'taskFlow/clear') {
      change = { action: 'clearFlow', itemId: m.itemId, revision: m.revision, version: m.version };
    } else if (m.type === 'queue/edit') {
      const { action, itemId, revision } = m;
      if (!['begin','save','cancel','remove'].includes(String(action)) ||
          !queue.items.some(row => row.itemId===itemId && row.revision===revision &&
            (action!=='remove' || (row.state==='waiting' && !row.taskFlow)))) return;
      change = { action, itemId, revision, ...(action === 'remove' ? {} : { editorId }), ...(action === 'save' ? { text: m.text } : {}) };
    } else if (m.type === 'queue/retryStep') {
      change = { action: 'retryStep', version: m.version, executionId: m.executionId };
    } else if (m.type === 'queue/continueItem') {
      const head = queue.items[0];
      if (!canForceContinue() || m.generation !== target.generation || !head ||
          m.itemId !== head.itemId || m.revision !== head.revision || m.executionId !== head.executionId) return;
      if (!selection(false)) {
        receive({type:'toast',level:'warn',text:t('模型不可用，请重新选择。')});
        return;
      }
      change = {action:'forceContinue', version:m.version, itemId:head.itemId, revision:head.revision,
        executionId:head.executionId, language:language()};
    } else if (m.type === 'queue/reviewStop' || m.acknowledgeUnknown) {
      change = { action: 'review', version: m.version, executionId: m.acknowledgeUnknown ?? m.executionId, keepPaused: m.type === 'queue/reviewStop' };
    } else {
      change = { action: m.type === 'queue/pause' ? 'pause' : 'resume', version: m.version };
    }
    const isDecision = change.action==='review' || change.action==='retryStep' || change.action==='forceContinue';
    if (queue.items[0]?.state==='unknown') {
      if (!isDecision) return;
      if ((!runtime.executionReady || runtime.failure) && change.action==='review' && !change.keepPaused) return;
    } else if (waiting) {
      const head=queue.items[0];
      if (waiting.flowHold) {
        if ((change.action!=='clearFlow' && change.action!=='resumeFlow') || change.itemId!==waiting.itemId ||
            change.revision!==waiting.revision || change.version!==waiting.waitingAt ||
            (change.action==='resumeFlow' && change.stepId!==waiting.flowHold.stepId)) return;
      } else if (change.action==='resume') {
        if (waiting.pause==='attachment' || head?.itemId!==waiting.itemId || change.version!==waiting.waitingAt) return;
      } else if (!['remove','clearFlow','resumeFlow'].includes(String(change.action)) ||
          change.itemId!==waiting.itemId || change.revision!==head?.revision ||
          (change.action!=='remove' && (waiting.pause==='attachment' || change.version!==waiting.waitingAt))) return;
    }
    let decision:ReviewRef | undefined;
    if (isDecision) {
      const item=queue.items[0];
      if (!queue.paused || item?.state!=='unknown' || !item.executionId || item.executionId!==change.executionId || queue.version!==change.version) return;
      const original = heldTurn?.owner.executionId===item.executionId ? heldTurn.owner.generation : item.claimGeneration ?? target.generation;
      decision={action:change.action==='retryStep'?'retryStep':change.keepPaused?'stop':'review',generation:original,
        version:queue.version,queueId:target.queueId,item,executionId:item.executionId};
      reviewing=decision;
    }
    // Navigation can dispose this bridge before the IPC promise resolves.
    // Reserve the expected revision now, never a right to edit on its own.
    const begin = change.action === 'begin' && Number.isSafeInteger(m.revision)
      ? { revision: Number(m.revision) + 1, inFlight: 'begin' as const } : undefined;
    if (begin) {
      if (pendingEdits.has(id)) return;
      pendingEdits.set(id, begin);
    }
    const lateBegin = () => {
      if (begin && pendingEdits.get(id) === begin) {
        pendingEdits.set(id, { revision: begin.revision });
        lease.refresh?.();
      }
    };
    // A queue that waits for the phone takes a moment to go on. Another click meanwhile is the same wish.
    const resume = change.action === 'resume';
    if (resume && resuming) return;
    resuming ||= resume;
    let conflict: Label | undefined;
    try {
      if (change.action === 'save') {
        change.attachments = await attachments.inputs(m.attachments);
        if (!canManageQueue() || runtime?.generation !== target.generation || editing.get(id) !== m.revision) return;
      }
      await invoke('change_queue', { target, change });
      if (begin && pendingEdits.get(id) === begin) {
        if (!live || runtime?.generation !== target.generation) {
          lateBegin();
          return;
        }
        pendingEdits.delete(id);
        editing.set(id, begin.revision);
      }
      if (!live || runtime?.generation !== target.generation) return;
      if (change.action === 'save' || change.action === 'cancel') {
        editing.delete(id); attachments.release(id);
      }
      if (decision && reviewing===decision && live) releaseReview(decision.executionId);
    } catch (reason) {
      if (decision) {
        if (!live || reviewing!==decision || runtime?.generation!==target.generation || queue.queueId!==decision.queueId) return;
        // A lost IPC acknowledgement is not permission to repeat the mutation.
        cancelReadBack();
        const job:ReadBack={generation:target.generation,minimum:decision.version,decision,attempts:0,manual:false,reading:false};
        readBack=job;
        // The reader now owns the decision, including the first successful
        // read. Do not project that read through the old in-flight write lock.
        reviewing=undefined;
        await readStatus(job);
        return;
      }
      if (begin) {
        if (!live || runtime?.generation !== target.generation) { lateBegin(); return; }
        if (pendingEdits.get(id) === begin) pendingEdits.set(id, { revision: begin.revision });
      }
      conflict = storageError(reason, '队列已变化，请核对最新内容。');
    } finally {
      if (decision && reviewing===decision) reviewing=undefined;
      if (resume) resuming = false;
    }
    try { await refresh(); } catch { review(); return; }
    if (live && conflict) receive({ type: 'toast', level: 'warn', text: t(conflict) });
    return live && !conflict;
  }
  /** Detach is a single write. A lost or rejected receipt only authorizes
   * a fresh read by the same window; never retry the mutation on remount. */
  function detach(target: object, rows: Map<string, number>) {
    const sent = Array.from(rows, ([id, revision]) => {
      const hint = { revision, inFlight: 'detach' as const };
      pendingEdits.set(id, hint);
      return { id, hint };
    });
    function finish(confirmed: boolean) {
      for (const { id, hint } of sent) {
        if (pendingEdits.get(id) !== hint) continue;
        if (confirmed) pendingEdits.delete(id);
        else pendingEdits.set(id, { revision: hint.revision });
      }
      lease.refresh?.();
      lease.forget();
    }
    void invoke('change_queue', { target, change: { action: 'detach', editorId } }).then(() => finish(true), () => finish(false));
  }
  /** Replay a running head in the target view. Historical control frames do not grant any permission. */
  function follow(owner: Execution, item: string, prompt: string) {
    if (!live || confirmedGeneration !== runtime?.generation || transport || queuePending || runtime?.recoveryPending || runtime?.failure || seen.has(owner.executionId) || active || owner.projectId !== projectId || owner.chatArea !== chatArea) return;
    const row = queue.items.find(value => value.itemId === item);
    // The head cannot vouch for an ambiguous submit. The original receipt
    // must be reconciled first; an existing watch is never torn down here.
    if (sends.has(sendKey) || (row?.state==='dispatching' && !same(runtime?.execution,owner))) return;
    // A late running poll cannot make a retained review head actionable again.
    if (!row || row !== queue.items[0] || (row.state !== 'running' && row.state !== 'dispatching') ||
        row.executionId !== owner.executionId || owner.generation !== runtime?.generation) return;
    const anchor = row.displayAnchor ?? owner.executionId;
    const position = row.flowDone !== undefined || row.autoCompacting ? stepPosition(row) : undefined;
    const turn = row.displayAnchor && Number.isSafeInteger(row.displayTurn) && row.displayTurn! > 0 ? row.displayTurn! : 0;
    const userId = row.imageTaskId ? `image-result-${row.imageTaskId}` : `cli-user-${anchor}`;
    // A snapshot can land between the native claim and transcript append. Wait
    // for the writer's next version instead of painting a placeholder user row.
    if (row?.imageTaskId && !painted.has(userId)) return;
    seen.add(owner.executionId); active = owner; itemId = item; stopping = false;
    const id = `cli-reply-${anchor}`;
    const previous = tasks.get(id);
    const parts = new Map<number, Segment>();
    const httpReports = new Map<string, HttpReport>();
    function applyHttp(tool: NonNullable<Segment['tool']>, report: HttpReport) {
      tool.httpReport = report;
      tool.input = undefined;
      delete tool.resultText;
      tool.status = report.stage === 'notSent' ? 'not_run' : report.stage === 'unknown' || report.stage === 'undelivered'
        ? 'unknown' : report.status !== undefined && report.status >= 400 ? 'failed' : 'success';
    }
    let disposition: Extract<Event,{type:'taskState'}> | undefined;
    let boundary = 0;
    const requests = new Map<string, RequestView>();
    const retried = new Map<string, number>();
    let final = new Set<number>();
    let usage: ReturnType<typeof usageSegment> | undefined;
    let relayCode: string | undefined;
    let seq = 0, compacting = false, compacted = false, localRevision = 0;
    const createdAt = row.submittedAtMs ?? Date.now();
    // Match the native history projection: pure images still have searchable, non-sensitive labels.
    const names = row.attachments.map(file => file.name);
    // Internal prompts, including automatic compaction, are never user input.
    const visiblePrompt = [prompt, ...names].filter(Boolean).join('\n');
    const automatic = !!row.autoCompacting;
    receive({ type: 'chat/running', running: true });
    const deferPrompt = automatic && !painted.has(userId);
    if (!deferPrompt && !row.imageTaskId && !painted.has(userId)) {
      receive({ type: 'message/append', message: { id: userId, role: 'user', createdAt, segments: [{ id: 'body', kind: 'text', text: visiblePrompt }] } });
      painted.set(userId, 0);
    }
    if (turn) paint();
    else if (!painted.has(id)) {
      receive({ type: 'message/append', message: { id, role: 'assistant', createdAt, segments: [], pending: true } });
      painted.set(id, 0);
    }
    /** A CLI terminal is not a task result. Only a committed disposition can promote text. */
    function paint(outcome?: Outcome, unconfirmed = false) {
      const visible = Array.from(parts, ([index, part]) => outcome === 'succeeded' && final.has(index) && part.text ? { ...part, final: true } : part);
      const shown = automatic && turn ? (compacted || (outcome === 'succeeded' && disposition?.phase === 'betweenSteps') ? [{id:'compact',kind:'compaction'}] : []) : visible;
      const segments = projectRequests(shown, Array.from(requests.values()), usage) as TaskPart[];
      if (relayCode && (outcome === 'failed' || outcome === 'unknown')) {
        if (turn) {
          for (const notice of taskNotices(relayCode, outcome, language())) segments.push({...notice, kind:'text', notice:true});
        } else segments.push({ id: `relay-${outcome}`, kind: 'text', notice: true, text: relayText(relayCode, outcome, language()) });
      }
      if (turn) {
        const phase: TaskPhase = !outcome ? 'running' : outcome === 'unknown' || disposition?.phase === 'review' ? 'review' :
          outcome === 'succeeded' ? disposition?.phase ?? 'review' : outcome === 'cancelled' ? 'cancelled' : disposition?.phase === 'paused' ? 'paused' : 'failed';
        // A local loss of subscription cannot occupy the durable revision:
        // a later authoritative checkpoint must still be able to settle it.
        localRevision = Math.min(999_998, Math.max(seq, localRevision + 1));
        const viewRevision = turn * 1_000_000 + (outcome && !unconfirmed ? 999_999 : localRevision);
        const next = taskProjection(previous, {projectId, queueId:queue.queueId, itemId:item, anchorId:anchor, executionId:owner.executionId,
          viewRevision, phase, elapsedMs:disposition?.elapsedMs ?? activity?.elapsedMs ?? previous?.taskView.elapsedMs,
          createdAt: phase === 'succeeded' ? disposition?.completedAtMs ?? Date.now() : createdAt }, segments);
        if (deferPrompt) tasks.set(id,next);
        else publishTask(next);
        return;
      }
      if (!relayCode && outcome && (outcome !== 'succeeded' || !parts.size)) {
        segments.unshift({ id: 'outcome', kind: 'text', text: t(outcomes[outcome]) });
      }
      receive({ type: 'message/patch', id, segments: segments.map(p => structuredClone(p.kind === 'retry' ? { ...p, kind: 'text' } : p)), pending: !outcome, requestSnapshot: requests.size > 0 });
    }
    // Reduce every packet immediately, but project the accumulated parts only once
    // per foreground frame. Control messages and terminal settlement never wait for RAF.
    let frame: number | undefined;
    function queuePaint() {
      if (frame !== undefined) return;
      frame = requestAnimationFrame(() => {
        frame = undefined;
        if (live && same(active, owner) && runtime?.generation === owner.generation) paint();
      });
    }
    function permissionText({name,input}: Extract<Event,{type:'permission'}>) {
      if (name === 'mcp__llsccaiHttp__credential_update') {
        if (!input || typeof input !== 'object' || !('id' in input) || typeof input.id !== 'string' ||
            !('credentialName' in input) || typeof input.credentialName !== 'string' || !('target' in input) || typeof input.target !== 'string' ||
            !('replace' in input) || typeof input.replace !== 'boolean') return t('凭据已更改，请重新加载后再编辑。');
        const title = translator(language())(input.replace ? '允许更新自动凭据「{name}」并替换凭据值？' : '允许更新自动凭据「{name}」的说明或授权范围？',
          {name:`${input.credentialName} (${input.id})`});
        const field = 'key' in input && typeof input.key === 'string' ? input.key : 'Body';
        return [title, 'name' in input && typeof input.name === 'string' && `${t('显示名称')} · ${input.name}`,
          'description' in input && typeof input.description === 'string' && `${t('用途说明')} · ${input.description || '—'}`,
          input.target.startsWith('http:') && t('HTTP 传输不加密。'), `${field} · ${input.target}`].filter(Boolean).join('\n');
      }
      if (name === 'mcp__llsccaiHttp__credential_create') {
        if (input && typeof input === 'object' && 'automatic' in input && input.automatic === true &&
            'id' in input && typeof input.id === 'string' && 'key' in input && typeof input.key === 'string' &&
            'target' in input && typeof input.target === 'string') {
          const warning = input.target.startsWith('http:') ? `\n${t('HTTP 传输不加密。')}` : '';
          return `${translator(language())('允许将本次响应中的值保存为自动凭据「{id}」？',{id: input.id})}${warning}\n${input.key} · ${input.target}`;
        }
        return t('允许当前对话打开项目凭据填写窗口？凭据值不会发给模型。');
      }
      if (name === 'mcp__llsccaiHttp__http_fetch' && input && typeof input === 'object' &&
          'credentialName' in input && typeof input.credentialName === 'string' &&
          'method' in input && typeof input.method === 'string' && 'target' in input && typeof input.target === 'string') {
        const warning = input.target.startsWith('http:') ? `\n${t('HTTP 传输不加密。')}` : '';
        return `${translator(language())('允许使用项目凭据「{name}」发送这一次请求？', {name: input.credentialName})}${warning}\n${input.method} ${input.target}`;
      }
      return `${name === 'mcp__llsccaiHttp__credential_list' ? t('允许模型查看当前项目的凭据列表？只提供说明和授权范围，不提供凭据值。') : name}\n${JSON.stringify(input, null, 2)}`;
    }
    function promptUser(e: Extract<Event,{type:'permission'|'question'}>) {
      const requestId = `${owner.executionId}:${token}:${e.requestId}`;
      if (controls.has(requestId) || disconnected || runtime?.failure) return;
      if (stopping || transport) { missedPrompt=true; return; }
      const questions = e.type === 'question' ? e.questions : [{ header: t('等待授权'),
        question: permissionText(e),
        ...(e.input && typeof e.input === 'object' && ((e.name === 'mcp__llsccaiHttp__http_fetch' && 'credentialName' in e.input) ||
          ((e.name === 'mcp__llsccaiHttp__credential_create' || e.name === 'mcp__llsccaiHttp__credential_update') && 'automatic' in e.input))
          ? { credentialRequest: true } : {}),
        options: [{ label: t('拒绝') }, { label: t('允许') }] }];
      controls.set(requestId, { id: e.requestId, permission: e.type === 'permission', busy: false });
      receive({ type: 'askUser/request', requestId, route: 'normal', executionId: owner.executionId, permission: e.type === 'permission', questions });
    }
    /** Consume strictly ordered events for this document, including the final patch before idle. */
    function deliver(packet: Packet) {
      if (!live || !same(active, owner) || !same(packet.owner, owner) || packet.sequence <= seq) return;
      if (packet.sequence !== seq + 1) { lost(); return; }
      seq = packet.sequence;
      const e = packet.event;
      if (e.type !== 'terminal' && same(packet.activity, owner)) acceptActivity(packet.activity);
      const key = 'segment' in e ? `cli-${e.segment}` : '';
      const modelRequestId = packet.modelRequestId;
      const scope = modelRequestId && requests.has(modelRequestId) ? { modelRequestId, executionId: owner.executionId } : {};
      if ('segment' in e && parts.has(e.segment) && parts.get(e.segment)?.modelRequestId !== scope.modelRequestId) return;
      // A later block means that this one is finished, also while the task goes on.
      if ('segment' in e) for (const [segment, part] of parts) if (part.thinking && segment < e.segment) part.thinking.complete = true;
      switch (e.type) {
        case 'request': {
          if (!updateRequest(requests, owner.executionId, modelRequestId, e.request) || !e.request.usage) return;
          break;
        }
        case 'todoSkipped': return;
        case 'nativeTodos': showTodos(e.snapshot); return;
        case 'taskState': disposition = e; return;
        case 'finalParts': final = new Set(e.segments); return;
        case 'text': case 'thinking': {
          if (turn && e.type === 'thinking') boundary++;
          const previous = parts.get(e.segment);
          const text = (previous?.thinking?.text ?? previous?.text ?? '') + e.delta;
          parts.set(e.segment, e.type === 'text' ? { ...scope, id: key, kind: 'text', text } : { ...scope, id: key, kind: 'text', thinking: { text, complete: false } });
          break;
        }
        case 'tool': {
          const prior = parts.get(e.segment);
          const create = e.name === 'mcp__llsccaiHttp__credential_create';
          const update = e.name === 'mcp__llsccaiHttp__credential_update';
          const automaticCredential = update || (create && !!e.input && typeof e.input === 'object' && 'automatic' in e.input && e.input.automatic === true);
          parts.set(e.segment, { ...scope, id: key, boundary: prior?.boundary ?? boundary, kind: 'tool',
            tool: { id: e.id, name: e.name, status: 'running', input: turn || create || update ? undefined : e.input,
              ...(automaticCredential ? { automaticCredential: true } : {}),
              ...(prior?.tool?.id === e.id && prior.tool.external ? { external: prior.tool.external } : {}) } });
          const tool=parts.get(e.segment)?.tool;
          const report=httpReports.get(e.id);
          if (report && tool && tool.name==='mcp__llsccaiHttp__http_fetch') applyHttp(tool,report);
          break;
        }
        case 'credentialHttp': {
          const {stage,status}=e.report;
          if (!['notSent','received','withheld','unknown','undelivered'].includes(stage)) return;
          const report:HttpReport={stage,...(typeof status==='number' && Number.isInteger(status) && status>=100 && status<=599 ? {status}: {})};
          const prior=httpReports.get(e.id)?.stage;
          httpReports.set(e.id,report);
          for(const part of parts.values()) if(part.tool?.id===e.id && part.tool.name==='mcp__llsccaiHttp__http_fetch') applyHttp(part.tool,report);
          if ((stage==='unknown'||stage==='undelivered') && prior!=='unknown' && prior!=='undelivered') receive({type:'mcp/lost',add:1});
          break;
        }
        case 'toolResult': {
          const tool = parts.get(e.segment)?.tool;
          if (tool?.id !== e.id || tool.httpReport) return;
          if (tool.external || tool.name === searchTool) {
            showExternal(tool, e.content, e.failed);
            // The same checked previews as for images that were read from the project.
            // A workflow keeps neither arguments nor results.
            if (turn) delete tool.resultText;
            else if (tool.status === 'success') tool.imageTokens = readResult(e.content, previews.read, e.failed)?.images;
            break;
          }
          tool.status = e.failed ? 'failed' : 'success'; tool.isError = e.failed;
          const media = tool.name === 'Read' ? readResult(e.content, previews.read, e.failed) : undefined;
          if (media) tool.imageTokens = media.images;
          if (!turn) tool.resultText = media?.text ?? (typeof e.content === 'string' ? e.content : JSON.stringify(e.content));
          break;
        }
        case 'external': {
          const tool = parts.get(e.segment)?.tool;
          if (tool?.id !== e.id) return;
          tool.external = { service: e.service, tool: e.tool, readOnly: e.readOnly };
          // Show the arguments of the real tool, not the call around them.
          if (tool.name === 'mcp__zonecodeMcp__call_tool' && !turn) tool.input = wrapped(tool.input);
          tool.status = { open: 'running', waiting: 'queued', unknown: 'unknown', notRun: 'not_run' }[e.state];
          if (e.state === 'unknown') receive({ type: 'mcp/lost', add: 1 });
          break;
        }
        case 'cloudFallback': receive({ type: 'toast', level: 'warn', text: t('云端图片准备失败，已按设置改用 Base64。') }); return;
        case 'toolsOmitted': receive({ type: 'toast', level: 'warn', text: t('已启用的 MCP 工具超出当前模型的上下文上限，本轮没有提供。请停用部分工具。') }); return;
        case 'relayIssue': relayCode = e.code; return;
        case 'retry': {
          // One line per request, updated in its place. A subagent's request has no part of its own to follow.
          const row = requests.get(e.request);
          if (row?.origin === 'compaction') return;
          const index = retried.get(e.request) ?? -1 - retried.size;
          retried.set(e.request, index);
          parts.set(index, { ...(row?.origin === 'main' ? { modelRequestId: e.request, executionId: owner.executionId } : {}),
            id: `cli-retry-${e.request}`, kind: 'retry', text: retryText(e, language()), waiting: e.state === 'waiting' });
          break;
        }
        case 'usage': usage = usageSegment(e); break;
        case 'compacting': compacting = true; receive({ type: 'compaction/started' }); return;
        case 'compacted':
          compacting = false;
          compacted = true;
          // Internal maintenance is already represented by the task boundary.
          receive(automatic && turn ? { type: 'execution/settled', compacting: true } :
            { type: 'compaction/finished', beforeTokens: e.before, afterTokens: e.after });
          return;
        case 'question': case 'permission': {
          boundary++;
          promptUser(e);
          return;
        }
        case 'closed': {
          const requestId = `${owner.executionId}:${token}:${e.requestId}`;
          if (controls.delete(requestId)) receive({ type: 'askUser/closed', requestId, resolution: e.resolution });
          return;
        }
        case 'terminal': {
          if (!Object.hasOwn(outcomes, e.outcome)) { review(); return; }
          for (const part of parts.values()) {
            if (part.thinking) part.thinking.complete = true;
            if (part.waiting) { part.waiting = false; part.text = t('重试已停止。'); }
            if (part.tool?.status === 'running' || part.tool?.status === 'queued') part.tool.status = 'pending';
          }
          // A failed native publication emits no committed taskState. Keep
          // room for the verified checkpoint on the next read.
          paint(e.outcome,e.outcome==='unknown' && !disposition);
          retire();
          if (e.outcome === 'unknown') {
            nativeHold = owner.executionId;
            heldTurn = {owner,item,anchor,turn,queueId:queue.queueId,version:queue.version,position};
            showQueue();
          }
          afterTerminal({owner, item, anchor, turn});
          return;
        }
      }
      queuePaint();
    }
    // At most one live channel may consume packets. Keep the reducer and its
    // sequence through reconnects; only permissions replayed as live by the
    // native observe_view are restored. Never replay an answer or a write.
    let token = 0, retries = 0, timer: number | undefined, reading = false;
    const delays = [250, 750, 1500];
    const valid = () => live && same(active,owner) && runtime?.generation === owner.generation &&
      (!runtime.conversationId || runtime.conversationId === queue.queueId) && itemId === item;
    function cancelRead() { window.clearTimeout(timer); timer = undefined; }
    function settleFrom(saved:OpenView) {
      if (!valid()) return false;
      const head = saved.queue.items.find(i => i.executionId === owner.executionId);
      if (head && (head.itemId !== item || head.state !== 'unknown' || !saved.queue.paused || saved.queue.items[0] !== head)) return false;
      const reply = saved.messages.find(r => r.id === `cli-reply-${owner.executionId}` && r.role === 'assistant');
      const held = head?.state === 'unknown' && !!saved.queue.paused;
      // Both the terminal and the review can land between polls. A retired
      // execution may have no persisted assistant row at all. Finish the local
      // stream as non-final before applying the independently proven snapshot.
      if (!head && runtime && reviewedElsewhere(saved, runtime, {
        owner,item,anchor,turn,position,queueId:queue.queueId,version:queue.version,
      })) {
        paint('unknown', true);
        retire();
        releaseReview(owner.executionId);
        return true;
      }
      if (turn) {
        const alias = projectHistory(saved,language(),previews,owner.generation).tasks.get(id);
        const confirmed = checkpoint(saved, {owner, item, anchor, turn}) &&
          alias?.taskView.itemId === item && alias.taskView.executionAliases.includes(owner.executionId);
        if (held) {
          if (alias?.taskView.phase === 'review' && alias.taskView.itemId === item && alias.taskView.executionAliases.includes(owner.executionId)) publishTask(alias,true);
          else paint('unknown',true);
        } else if (confirmed && alias) {
          if (deferPrompt && !saved.messages.some(r=>r.id===userId)) tasks.set(id,alias);
          else if (!deferPrompt) publishTask(alias,true);
        } else return false;
      } else {
        const terminal = saved.messages.find(r => r.id === `recovered:${owner.executionId}` && r.role === 'assistant' && r.committedItem === item)?.outcome;
        if (!held && ((!terminal && reply?.committedItem !== item) || terminal === 'unknown')) return false;
        const result = held ? 'unknown' : terminal ?? reply?.outcome;
        const footer = reply?.usage ? usageSegment(reply.usage) : usage;
        const segments: unknown[] = reply ? savedParts(reply.requestTrace,id,displaySegments(reply,language()),footer) : [];
        if (result && !reply?.segments.some(s=>s.id===`relay-${result}`)) segments.push({id:'outcome',kind:'text',text:t(outcomes[result])});
        if (!reply && footer) segments.push(footer);
        receive({type:'message/patch',id,segments,pending:false});
      }
      if (held) {
        nativeHold = owner.executionId;
        heldTurn = {owner,item,anchor,turn,queueId:queue.queueId,version:queue.version,position};
      }
      retire();
      return true;
    }
    function exhausted(stillRunning = false) {
      cancelRead();
      // Only a verified running claim warrants a reconnect label. If its
      // disposition is missing, the cached queue row is stale, not running.
      reconnect = stillRunning ? 'watch' : 'read';
      if (!stillRunning) paint('unknown',true);
      receive({type:'chat/running',running:false});
      showQueue();
    }
    function schedule(stillRunning = false) {
      if (!valid() || !disconnected || timer !== undefined) return;
      const delay = delays[retries++];
      if (delay === undefined || runtime?.failure) { exhausted(stillRunning); return; }
      timer = window.setTimeout(() => {timer=undefined;void recover(true);},delay);
    }
    async function recover(attach:boolean) {
      if (!valid() || reading || !disconnected) return;
      const epoch=token;
      reading=true;
      try {
        const saved=await loadArea({projectId,chatArea},false,false,editorId);
        if (!valid() || epoch!==token) return;
        if (saved.state !== 'open' || saved.queue.queueId !== queue.queueId || saved.queue.version < queue.version) {schedule();return;}
        if (pendingSnapshot(saved)) return;
        const head=saved.queue.items[0];
        if (head?.executionId===owner.executionId && head.itemId===item && ['running','dispatching'].includes(head.state)) {
          queue=saved.queue;
          if (attach && !runtime?.failure) {reading=false;watch();}
          else schedule(true);
        } else if (settleFrom(saved)) applySnapshot(saved);
        else exhausted();
      } catch {if (valid() && epoch===token) schedule();}
      finally {reading=false;}
    }
    function lost() {
      if (!valid()) return;
      token++; disconnected=true; reconnect=false;
      closeControls(); showQueue();
      void recover(false);
    }
    function watch() {
      if (!valid()) return;
      const epoch=++token;
      const current = () => valid() && epoch===token;
      function connected(identity:Execution) {
        if (!current() || !same(identity,owner) || !disconnected) return;
        disconnected = reconnect = false;
        if (tasks.get(id)?.taskView.phase === 'review') paint();
        receive({type:'chat/running',running:true});showQueue();
        void checkSend();
      }
      const attached = new Channel<Execution>(connected);
      const events = new Channel<Packet>(packet=>{
        if (!current() || !same(packet.owner,owner)) return;
        connected(packet.owner);
        if (packet.sequence <= seq && (packet.event.type==='permission' || packet.event.type==='question')) {
          if (epoch>1) promptUser(packet.event);
          return;
        }
        deliver(packet);
      });
      void invoke('watch_execution',{execution:owner,events,attached}).catch(()=>{if(current())lost();});
    }
    observer={
      // A queue row never authorizes a prompt. Ask the original native
      // observer for a fresh replay, which filters withdrawn controls.
      replay() { if (valid()) { disconnected=true; reconnect=false; watch(); } },
      hold() {
        // A generation change invalidates the channel. Freeze its local text
        // before dispose cancels the final animation frame.
        if (!valid()) return;
        paint('unknown',true);
        nativeHold=owner.executionId;
        heldTurn={owner,item,anchor,turn,position,queueId:queue.queueId,version:queue.version};
      },
      snapshot(saved) {
        if (settleFrom(saved)) return true;
        if (!disconnected && saved.queue.items[0]?.executionId!==owner.executionId) lost();
        return false;
      },
      retry(){if(valid() && disconnected && reconnect && !reading){reconnect=false;retries=0;showQueue();void recover(true);}},
      dispose(){token++;cancelRead();if(frame!==undefined)cancelAnimationFrame(frame);
        if (stopping || compacting) receive({type:'execution/settled',compacting});}
    };
    watch();
  }
  /** Use immutable queue and catalog identities. An absent or malformed receipt is never an invitation to retry. */
  async function submit(m: Message): Promise<Label | undefined> {
    const flow = typeof m.text === 'string' && /(?:^|\s)@llsccai-task(?=\s|$)/i.test(m.text);
    const manual = m.type === 'tokenBudget/compactNow';
    if (!live || submitting || sends.has(sendKey)) {
      if (!manual && live) receipt(m, false);
      return '本区有未结束的任务，输入已保留。';
    }
    if (typeof m.text === 'string' && /^\s*@llsccai-continue(?:\s|$)/i.test(m.text)) {
      const original = resume;
      if (!original || original.text !== m.text || !Array.isArray(m.attachments) || m.attachments.length ||
          !owner() || m.queueId !== queue.queueId || !matchesFlow(original,queue.items[0]) || !queue.paused) {
        receipt(m, false); receive({ type: 'toast', level: 'warn', text: t('队列已变化，请核对最新内容。') });
        void refresh().catch(review); return;
      }
      submitting = true;
      try {
        const accepted = await change({ type: queue.items[0]?.taskFlow ? 'taskFlow/resume' : 'queue/resume',
          queueId: queue.queueId, version: original.version, itemId: original.id, revision: original.revision, stepId: original.stepId });
        if (accepted) resume = undefined;
        if (live) receipt(m, !!accepted);
      } finally { submitting = false; }
      return;
    }
    const model = selection(flow);
    if (!owner() || !runtime || m.queueId !== view.queue.queueId || !model || !Array.isArray(m.attachments)) {
      if (manual) return '请先启动本区 CLI 并选择可用模型。';
      receipt(m, false);
      receive({ type: 'toast', level: 'warn', text: t(!model ? '模型不可用，请重新选择。' : !Array.isArray(m.attachments) ? invalidFile : '本区有未结束的任务，输入已保留。') });
      return;
    }
    const generation = runtime.generation;
    let pending: PendingSend | undefined;
    submitting = true;
    try {
      const batch = m.attachments.length ? await attachments.inputs(m.attachments) : [];
      if (!live) return;
      if (owner()?.generation !== generation || typeof m.submissionId!=='string' || !m.submissionId ||
          typeof m.draftRevision!=='number' || !Number.isSafeInteger(m.draftRevision) || m.draftRevision<0) throw '本区有未结束的任务，输入已保留。';
      const command = /^\s*\/[a-z0-9_-]+(?::[a-z0-9_-]+)*(?=\s|$)/i.test(String(m.text));
      const identity = {projectId,chatArea,generation,queueId:queue.queueId,submissionId:m.submissionId,draftRevision:m.draftRevision};
      pending = {...identity, command, manual, workflow:flow, contextGeneration:runtime.contextGeneration, before:queue.version, mount};
      sends.set(sendKey,pending);
      const saved = await submitOnce({ ...identity, ...model, text:m.text, attachments:batch, ...(flow?{workflow:true}:{}) });
      if (!live || sends.get(sendKey)!==pending) return;
      const matches=matchesSend(pending,saved,generation);
      if (matches) {
        pending.itemId=saved.itemId; pending.version=saved.version;
        pending.execution=saved.execution??undefined;
      }
      if (!matches || runtime?.generation!==generation || runtime.failure || runtime.recoveryPending || queuePending ||
          (command && saved.kind!=='written')) {
        uncertainSend(pending); return;
      }
      submitting = false;
      settleSend(pending,'accept');
      void refresh().catch(review);
    } catch (error) {
      if (!live) return;
      const message = storageError(error, uncertain);
      if (pending && message===uncertain) { uncertainSend(pending); return; }
      if (pending) settleSend(pending,'reject');
      else if (!manual) receipt(m,false);
      if (manual) return message;
      receive({ type: 'toast', level: message === '本区有未结束的任务，输入已保留。' ? 'warn' : 'error', text: t(message) });
    } finally { submitting = false; }
  }
  /** A click is an intent, not a completion event. The ordered channel owns all visible terminal changes. */
  async function stop(m: Message) {
    const execution = active;
    if (!execution || transport || disconnected || stopping || (m.executionId !== undefined ? m.executionId !== execution.executionId : !itemId || m.queueItemId !== itemId)) return;
    const prompt = m.requestId === undefined ? undefined : controls.get(String(m.requestId));
    if (m.requestId !== undefined && (!prompt || prompt.busy)) return;
    stopping = true;
    showQueue();
    receive({ type: 'toast', level: 'info', text: t('正在核对停止结果…') });
    try { await invoke('stop_execution', { execution, ...(prompt ? { requestId: prompt.id } : {}) }); }
    catch (reason) {
      if (!live || !same(active, execution)) return;
      if (prompt && reason === 'STALE_EXECUTION') {
        stopping = false;
        showQueue();
        void checkSend();
        receive({ type: 'execution/settled', compacting: false });
        if (controls.get(String(m.requestId)) === prompt) receive({ type: 'execution/rejected', requestId: m.requestId, text: t('操作尚未完成。记录已保留，请核对任务结果。') });
      } else review();
    }
  }
  /** Grant only by an explicit option index. The labels and free text never determine access. */
  async function answer(m: Message) {
    const execution = active;
    const local = String(m.requestId);
    const control = controls.get(local);
    if (!execution || m.executionId !== execution.executionId || !control || control.busy || stopping || transport) return;
    const replies = Array.isArray(m.replies) ? m.replies : [];
    let decision: Record<string, unknown>;
    if (m.cancelled === true) decision = { action: 'cancel' };
    else if (control.permission) {
      const row = replies[0];
      if (replies.length !== 1 || row?.index !== 0 || row.custom || !Array.isArray(row.choices) || row.choices.length !== 1 || ![0, 1].includes(row.choices[0])) return;
      decision = { action: row.choices[0] === 1 ? 'allow' : 'deny' };
    } else decision = { action: 'respond', replies };
    control.busy = true;
    try {
      const ack = await invoke<{ execution: Execution; requestId: string; resolution: string }>('answer_execution', { execution, requestId: control.id, decision });
      if (!live || !same(active, execution) || controls.get(local) !== control) return;
      const valid = decision.action === 'respond' ? ['single','multiple','custom','mixed'] :
        [decision.action === 'allow' ? 'allowed' : decision.action === 'deny' ? 'denied' : 'cancelled'];
      if (!same(ack?.execution, execution) || ack.requestId !== control.id || !valid.includes(ack.resolution)) throw new Error('Invalid receipt');
      controls.delete(local);
      receive({ type: 'askUser/closed', requestId: local, resolution: ack.resolution });
    } catch {
      if (!live || !same(active, execution) || controls.get(local) !== control) return;
      control.busy = false;
      receive({ type: 'execution/rejected', requestId: local, text: t('操作尚未完成。记录已保留，请核对任务结果。') });
    }
  }
  // The menu owns only the row and revision it showed. Never resume a different
  // queued item, discard a running turn, or silently acknowledge an unknown result.
  type FlowTarget = { version: number; id: string; revision: number; generation: number; stepId: string | null };
  let menu: (FlowTarget & { prompt: Message }) | undefined;
  let resume: (FlowTarget & { text: string }) | undefined;
  function matchesFlow(target: FlowTarget, row: OpenView['queue']['items'][number] | undefined) {
    return row && row.itemId === target.id && row.revision === target.revision && row.state === 'waiting' &&
      !row.executionId && !row.flowStatus?.requiresReview && target.generation === runtime?.generation &&
      target.version === queue.version && (row.plan?.tasks[row.flowDone ?? 0]?.id ?? null) === target.stepId;
  }
  function openFlow() {
    const item = queue.items.find(row => row.flowDone !== undefined);
    if (!item) { receive({ type: 'taskFlow/start' }); return; }
    const done = item.flowDone ?? 0;
    const target = { version: queue.version, id: item.itemId, revision: item.revision, generation: runtime?.generation ?? 0,
      stepId: item.plan?.tasks[done]?.id ?? null };
    const steps = item.plan?.tasks.map(task => task.title) ?? (item.taskFlow ? [] : item.text.split(/\r?\n/));
    const canClear = !!owner(item.itemId) && !!matchesFlow(target,item);
    const prompt = { type: 'taskFlow/restorePrompt', title: item.plan?.title || item.text,
      summary: steps[done] || item.plan?.summary || item.text, progress: steps.length ? `${done}/${steps.length}` : '' };
    menu = canClear ? { ...target, prompt } : undefined;
    receive({ ...prompt, canClear, canContinue: canClear && !!queue.paused && item === queue.items[0] });
  }
  async function flowChoice(choice: unknown) {
    const selected = menu; menu = undefined;
    if (!selected || choice === 'dismiss') return;
    const row = queue.items.find(item => item.itemId === selected.id);
    if (!owner(selected.id) || !row || !matchesFlow(selected,row) || row.flowDone === undefined) {
      receive({ type: 'toast', level: 'warn', text: t('队列已变化，请核对最新内容。') });
      void refresh().catch(review); return;
    }
    if (choice === 'continue' && queue.items[0] === row && queue.paused) {
      // For the recovered submission, this explicit choice is bound to the
      // confirmed paused head. Never replace the user's retained draft.
      if (waiting?.itemId===row.itemId && waiting.waitingAt===queue.version) {
        await change({type:row.taskFlow?'taskFlow/resume':'queue/resume',queueId:queue.queueId,
          itemId:row.itemId,revision:row.revision,version:selected.version,stepId:selected.stepId});
        return;
      }
      const i = row.flowDone;
      const task = row.plan?.tasks[i];
      const title = task?.title ?? (row.taskFlow ? row.text : row.text.split(/\r?\n/)[i]);
      const text = `@llsccai-continue ${title}\ntaskId: ${JSON.stringify(task?.id ?? `${row.itemId}:${i}`)}${task?.description ? `\n${task.description}` : ''}`.trim().replace(/\r\n?/g, '\n');
      resume = { ...selected, text };
      receive({ type: 'taskFlow/continueDraft', text });
    } else if (choice === 'clear') {
      const recovering=!!waiting;
      const cleared=await change({type:'taskFlow/clear',queueId:queue.queueId,
        version:selected.version,itemId:row.itemId,revision:row.revision});
      if (!recovering && cleared && !queue.items.some(item=>item.itemId===row.itemId)) receive({type:'taskFlow/start'});
    }
  }
  async function compactNow() {
    const error = active || submitting || !owner() || queue.paused || queue.items.length || runtime?.status !== 'idle'
      ? '本区有未结束的任务，输入已保留。' : await submit({ type: 'tokenBudget/compactNow', queueId: queue.queueId,
        text: '/compact', attachments: [], submissionId: crypto.randomUUID(), draftRevision: 0 });
    if (live && error) receive({ type: 'compaction/failed', error: t(error) });
  }
  return {
    initialRows,
    restoreTodos() { showTodos(view.nativeTodos); },
    /** Resume observation, not execution, on an area switch. A stale process snapshot cannot own a new chat. */
    update(next?: RuntimeState) {
      if (!live || !next || next.projectId !== projectId || next.chatArea !== chatArea) return;
      if (runtime && runtime.generation > next.generation) return;
      if (next.conversationId && next.conversationId !== queue.queueId) {
        // Only a newly mounted document can acquire this conversation again.
        live = false;
        cancelReadBack();
        if (active) retire();
        reviewing=undefined;
        showQueue(); return;
      }
      const prev = runtime;
      const couldManageFlow = waiting?.flowHold && canManageQueue();
      const changedGeneration = !!prev && prev.generation !== next.generation;
      const reload = confirmedGeneration !== next.generation && (!prev || changedGeneration ||
        (next.executionReady && (!prev.executionReady || prev.recoveryPending || prev.failure)));
      const decision = changedGeneration ? readBack?.decision ?? reviewing : undefined;
      const lost = prev?.recoveryPending && prev.outcome==='unknown' && prev.execution &&
        prev.execution.generation===prev.generation && prev.execution.projectId===projectId && prev.execution.chatArea===chatArea &&
        prev.conversationId===queue.queueId ? prev.execution : undefined;
      if (changedGeneration && active && (same(lost,active) || same(next.retired,active))) observer?.hold();
      const turn = heldTurn?.owner.executionId===nativeHold ? heldTurn : undefined;
      const original = turn?.owner ?? lost;
      const recovery = changedGeneration && !decision ? readBack?.recovery ??
        (original && (lost || next.retired) ? {owner:original,turn,version:prev.queueVersion} : undefined) : undefined;
      if (changedGeneration) {
        reviewing=undefined;
        manualRead=false;
        cancelReadBack();
        if (active) retire();
        activity = pendingActivity = undefined;
        if (decision || recovery) {
          readBack={generation:next.generation,minimum:queue.version,decision,recovery,
            attempts:0,reading:false,manual:false};
        }
      }
      runtime = next;
      if (!prev) bindHeldHead();
      if (next.contextGeneration !== undefined && next.contextGeneration > contextGeneration) {
        contextGeneration = next.contextGeneration;
        todoRevision = todoRebuild = 0;
        receive({type:'nativeTodos/reset', projectId, queueId:queue.queueId, contextGeneration});
      }
      if (next.outcome === 'unknown' && !active && next.execution && next.execution.generation===next.generation &&
          next.execution.projectId===projectId && next.execution.chatArea===chatArea &&
          !reviewed.has(next.execution.executionId) && (next.queueVersion ?? queue.version) >= queue.version) {
        nativeHold = next.execution.executionId;
        const head=queue.items[0];
        if (head?.executionId===nativeHold && heldTurn?.owner.executionId!==nativeHold) {
          heldTurn={owner:next.execution,item:head.itemId,anchor:head.displayAnchor??nativeHold,turn:head.displayTurn??0,
            queueId:queue.queueId,version:queue.version,position:stepPosition(head)};
        }
      }
      const ahead = (next.queueVersion ?? 0) > queue.version;
      const incoming = next.status === 'running' && next.execution && same(next.activity, next.execution) ? next.activity : undefined;
      if (incoming && bound(incoming)) acceptActivity(incoming);
      else if (ahead && incoming && incoming.queueId === queue.queueId && incoming.generation === next.generation &&
               !seen.has(incoming.executionId)) pendingActivity = incoming;
      else pendingActivity = undefined;
      // The process poll also carries clock observations. Never perform a queue
      // read or rebuild the editor for a new sample of an unchanged execution.
      if (!prev || prev.generation !== next.generation || prev.executionReady !== next.executionReady || prev.cwd !== next.cwd ||
          prev.recoveryPending !== next.recoveryPending || prev.failure !== next.failure ||
          (queue.paused && next.failure && (prev.outcome !== next.outcome || prev.queueVersion !== next.queueVersion)) ||
          ((prev.queueVersion ?? 0) > queue.version) !== ahead ||
          (couldManageFlow !== undefined && couldManageFlow !== canManageQueue()) ||
          prev.contextTokens !== next.contextTokens || prev.contextLimit !== next.contextLimit || prev.compactAt !== next.compactAt ||
          (prev.status !== next.status && !active)) showQueue();
      // A new writer can have exactly the old version, even with a pending
      // publication. Pair its lookup with a fresh load, not the old baseline.
      // Starting may have already loaded this generation before the handshake.
      const pollChanged = prev && prev.queueVersion !== next.queueVersion &&
        (waitingForPoll(prev) || waitingForPoll(next));
      const recheck = waiting && !ahead && next.executionReady && !next.failure && !next.recoveryPending &&
        (!prev?.executionReady || changedGeneration || prev.failure || prev.recoveryPending || pollChanged);
      if (recheck && confirmedGeneration===next.generation) void checkSend();
      if (!prev && pendingEdits.size && !queuePending && !next.recoveryPending) {
        void refresh().catch(review);
        return;
      }
      if (queuePending && !next.recoveryPending && (changedGeneration || prev?.recoveryPending || ahead && next.queueVersion!==prev?.queueVersion)) {
        if (readBack) void readStatus(readBack); else void refresh().catch(review);
        return;
      }
      if (readBack && (decision || recovery)) { void readStatus(readBack); return; }
      // A failed slot can already see the committed external disposition.
      // Recheck on readiness, even if the new process starts at that same version.
      if (turn && prev && (changedGeneration || !prev.executionReady || prev.failure || prev.recoveryPending) &&
          next.executionReady && !next.failure && !next.recoveryPending) {
        if (readBack) void readStatus(readBack); else void refresh().catch(review);
        return;
      }
      if (reload || (recheck && confirmedGeneration!==next.generation) ||
          (ahead && (prev?.generation !== next.generation || prev?.queueVersion !== next.queueVersion)) ||
          (active && prev?.status==='running' && next.status!=='running' && next.outcome)) {
        void refresh().catch(review); return;
      }
      const head = queue.items[0];
      if (next.execution && next.status === 'running' && head?.executionId === next.execution.executionId && !submitting) follow(next.execution, head.itemId, head.text);
    },
    addFiles: attachments.addFiles,
    /** Route only explicit execution messages; preference handling stays in the existing host. */
    post(m: Message) {
      if (!live) return;
      if (['queue/preview', 'queue/pick', 'file/pick', 'file/importClipboardImages'].includes(m.type)) attachments.post(m);
      if (m.type === 'queue/submit') void submit(m);
      if (m.type === 'taskFlow/open') openFlow();
      if (m.type === 'taskFlow/restoreChoice') void flowChoice(m.choice);
      if (m.type === 'context/usage') receive({ type: 'tokenBudget/empty', limit: runtime?.contextLimit, threshold: runtime?.compactAt, text: t('本区尚无用量数据，需要 CLI 返回单次消息的用量。') });
      if (m.type === 'tokenBudget/compactNow') void compactNow();
      if (m.type === 'queue/read') {
        if (disconnected) observer?.retry();
        else if (readBack?.manual) void readStatus(readBack);
        else if (!readBack) {
          if (manualRead && !sendRead) checked='';
          void refresh().catch(review);
        }
      }
      if (['queue/edit', 'queue/pause', 'queue/resume', 'queue/reviewStop', 'queue/continueItem', 'queue/retryStep'].includes(m.type)) void change(m);
      if (m.type === 'user/cancel') void stop(m);
      if (m.type === 'askUser/answers') void answer(m);
    },
    /** Late events lose display ownership, not the original native execution. */
    dispose() {
      const releaseEdits = canManageQueue();
      live = false; reviewing=undefined; cancelReadBack(); observer?.dispose(); observer=undefined; controls.clear();
      if (lease.refresh === refreshLease) lease.refresh = undefined;
      for (const id of editing.keys()) attachments.release(id);
      if (runtime && editing.size) {
        if (!releaseEdits) {
          for (const [id, revision] of editing) pendingEdits.set(id, { revision });
        } else detach({ projectId, chatArea, queueId: queue.queueId, generation: runtime.generation }, editing);
      }
      lease.forget();
    },
  };
}
