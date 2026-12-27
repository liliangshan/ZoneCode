import { keptSteps, matchesKept, scopedDecisions } from './reviewEvidence';
import { alignedClear, verifiedClear } from '../../packages/chat-ui/taskEvidence.js';
import type { AreaView, TaskDelta, ClearGaps, PhaseLink, HttpReport } from './storage';
import { projectRequests, usageSegment, updateRequest } from './requestProjection';

export type TaskPart = {
  id: string; kind: string; executionId?: string; modelRequestId?: string; text?: string;
  thinking?: { text: string; complete: boolean };
  final?: boolean; notice?: boolean; boundary?: number; delivery?: boolean; usageRevision?: number; completedAtMs?: number; elapsedMs?: number;
  native?: boolean; usage?: ReturnType<typeof usageSegment>['usage']; origin?: 'main'|'child'|'compaction';
  tool?: { id: string; name: string; status: string; httpReport?: HttpReport; automaticCredential?: boolean; isError?: boolean; imageTokens?: string[]; summaryOnly?: boolean; call?: string; external?: { service: string; tool: string } };
};
type View = Pick<TaskDelta, 'itemId'|'queueId'|'anchorId'|'phase'|'viewRevision'|'elapsedMs'|'truncated'> & {
  format: 1; projectId: string; executionAliases: string[]; clearTail?: string[]; clearGaps?: ClearGaps; phaseVersion?: number; phaseLink?: PhaseLink;
};
export type TaskMessage = { id: string; role: 'assistant'; createdAt: number; taskView: View; segments: TaskPart[]; pending: boolean };
type Delta = Omit<View, 'executionAliases'|'format'> & { executionId: string; createdAt: number };
const safeTools = new Set(['Read','Write','Edit','Bash','Grep','Glob','WebSearch','WebFetch','TodoWrite','NotebookEdit','AskUserQuestion','Agent','Task','Workflow']);

/** One projection for live and restored deltas. Never pass arguments, results,
 * credentials or interactive controls into the task cache. Thinking is what the
 * provider returned for display. It keeps its own kind and is never reply text.
 * `call` only names the call, so that an opened row can ask for its details. */
export function taskProjection(previous: TaskMessage | undefined, delta: Delta, parts: TaskPart[]): TaskMessage {
  const { executionId, createdAt, ...task } = delta;
  const id = `cli-reply-${task.anchorId}`;
  const prior = previous?.taskView;
  if (previous && prior && (prior.queueId !== task.queueId || prior.itemId !== task.itemId || prior.anchorId !== task.anchorId ||
      prior.projectId !== task.projectId || prior.phase === 'cleared' || prior.viewRevision >= task.viewRevision)) return previous;
  const executionAliases = [...new Set([...(prior?.executionAliases ?? []), executionId])];
  const segments: TaskPart[] = previous?.segments.filter(part => part.executionId !== executionId && !(part.notice && part.id.endsWith(':review-hint'))).map(part =>
    part.final || part.notice ? { ...part, final: false, notice: false } : part) ?? [];
  const finalRequests = new Set(parts.filter(p => p.final && p.kind === 'text' && p.text).map(p => p.modelRequestId));
  // A turn total is not a receipt for the last request. Only put it under the
  // answer when this is the entire visible response, without inventing an owner.
  const direct = finalRequests.size === 1 && parts.every(p => p.kind === 'usage' || p.kind === 'retry' || p.thinking || (p.kind === 'text' && p.final));
  for (const p of parts) {
    const common = { id: `${executionId}:${p.id}`, executionId, ...(p.modelRequestId ? {modelRequestId:p.modelRequestId} : {}) };
    if (p.tool) {
      const { name, status, imageTokens, external } = p.tool;
      const publicName = name.startsWith('mcp__llsccaiTask__') ? 'Workflow' : safeTools.has(name) ? name : 'Tool';
      const images = name === 'Read' && status === 'success' && imageTokens?.length ? imageTokens : undefined;
      segments.push({ ...common, boundary: p.boundary, kind: 'tool', delivery: !!images?.length,
        tool: { id: common.id, name: publicName, status, summaryOnly: true, call: p.tool.id, isError: status === 'failed', imageTokens: images,
          ...(p.tool.httpReport ? { httpReport: p.tool.httpReport } : {}),
          ...(p.tool.automaticCredential === true ? { automaticCredential: true } : {}),
          ...(external ? { external: { service: external.service, tool: external.tool } } : {}) } });
    } else if (p.kind === 'usage') {
      const final = task.phase === 'succeeded' && (p.modelRequestId ? finalRequests.has(p.modelRequestId) : direct);
      // The parent call was needed by projectRequests to position child receipts,
      // but is not display data. Do not forward raw call IDs to the renderer.
      const { usage, usageRevision, origin, completedAtMs, elapsedMs } = p;
      segments.push({ ...common, kind:'usage', native:true, usage, usageRevision, origin, completedAtMs, elapsedMs, final });
    } else if (p.thinking) {
      if (p.thinking.text.trim()) segments.push({ ...common, kind: 'thinking', thinking: { text: p.thinking.text,
        complete: p.thinking.complete || task.phase !== 'running' } });
    } else if (p.kind === 'text' && p.text) {
      segments.push({ ...common, kind: 'text', text: p.text, final: task.phase === 'succeeded' && p.final === true, notice: p.notice });
    } else if (p.kind === 'retry') segments.push({ ...common, kind: 'retry', text: p.text });
    else if (p.kind === 'compaction') segments.push({ ...common, kind: 'compaction' });
  }
  // A merged task's final answer belongs to its last committed turn, not the first step.
  return { id, role: 'assistant', createdAt, segments,
    pending: task.phase === 'running' || task.phase === 'betweenSteps',
    taskView: { ...task, format: 1, executionAliases, truncated: !!(prior?.truncated || task.truncated) } };
}

/** Only an explicit, higher clear with a native, ordered gap proof may
 * shorten the alias list. Retained bodies must still be present in order. */
export function acceptsTask(old:TaskMessage, next:TaskMessage, restored:boolean) {
  const a=old.taskView, b=next.taskView, aliases=b.executionAliases;
  if (a.projectId!==b.projectId || a.queueId!==b.queueId || a.itemId!==b.itemId || a.anchorId!==b.anchorId ||
      b.viewRevision<a.viewRevision || (a.phase==='cleared' && (b.phase!=='cleared'||b.viewRevision!==a.viewRevision))) return false;
  if ((b.clearGaps || b.clearTail) && a.phase!=='cleared') return restored && verifiedClear(old,next);
  if (a.executionAliases.every((id,i)=>aliases[i]===id)) return b.viewRevision!==a.viewRevision || aliases.length===a.executionAliases.length;
  return restored && verifiedClear(old,next);
}

/** Copy only the identity of a verified keep-step, never the submission or
 * review capability. A later queue revision must re-establish its own state. */
export function keptStep(view: AreaView, generation?: number): PhaseLink | undefined {
  if (view.state !== 'open' || !generation) return;
  const d = scopedDecisions(view).find(d => matchesKept(view.queue,d) && d.generation === generation);
  if (!d?.turn) return;
  return {format:1,executionId:d.executionId,generation:d.generation,turn:d.turn};
}

/** Native restore already validated the transcript boundaries and checked the
 * aliases against submissions and results. Keep old, unstructured rows intact. */
export function taskHistory<T extends { id: string }>(view: AreaView, plain: (row: AreaView['messages'][number]) => T,
  notices: (row: AreaView['messages'][number]) => {id: string; text: string}[], generation?: number, decision = keptStep(view,generation)) {
  const links=keptSteps(view,generation);
  const last=links?.at(-1);
  if (!decision && last && view.state==='open' && last.turn===view.queue.items[0]?.displayTurn) decision=last;
  const tasks = new Map<string, TaskMessage>();
  const rows: (T | TaskMessage)[] = [];
  const positions = new Map<string, number>();
  const maintenance = new Set<string>();
  for (const row of view.messages) {
    const trace = row.requestTrace, task = trace?.task;
    if (!trace || trace.format !== 1 || !task || row.role !== 'assistant' || row.id !== `cli-reply-${trace.executionId}` ||
        !task.anchorId || !task.itemId || !task.queueId || (view.state === 'open' && view.queue.queueId !== task.queueId) ||
        !Number.isSafeInteger(task.viewRevision) || task.viewRevision < 1 || !Array.isArray(task.tools) || task.tools.length > 1024 ||
        trace.spans.map(s => s.text).join('') !== (row.segments.find(p => p.id === 'body')?.text ?? '')) {
      rows.push(plain(row)); continue;
    }
    // A reader can arrive after transcript append but before queue settlement.
    // Leave that delta to the live replay; its candidate revision must not pin
    // the anchor above the arriving stream or an eventual committed terminal.
    if (task.phase === 'review' && view.state === 'open' && view.queue.items.some(item =>
      item.itemId === task.itemId && item.executionId === trace.executionId && ['running','dispatching'].includes(item.state))) continue;
    // The writer normally returns baseline history. Never promote a malformed
    // pending snapshot on initial mount, before the first runtime poll.
    if (view.state==='open' && view.queuePending && task.phase==='succeeded' &&
        view.queue.items.some(item=>item.executionId===trace.executionId)) continue;
    const seen = new Map();
    if (!trace.requests.every(r => updateRequest(seen, trace.executionId, r.modelRequestId, r))) { rows.push(plain(row)); continue; }
    const final = new Set(trace.finalSegments);
    const body: (TaskPart & { segment: number })[] = trace.spans.map(s => ({ segment: s.segment, id: `cli-${s.segment}`, kind: 'text', text: s.text,
      modelRequestId: s.modelRequestId ?? undefined, final: final.has(s.segment) }));
    for (const t of task.thinking ?? []) body.push({ segment: t.segment, id: `cli-${t.segment}`, kind: 'thinking',
      modelRequestId: t.modelRequestId ?? undefined, thinking: { text: t.text, complete: true } });
    for (const t of task.tools) body.push({ segment: t.segment, id: `cli-${t.segment}`, kind: 'tool', modelRequestId: t.modelRequestId ?? undefined,
      boundary: t.boundary, tool: { id: t.callId, name: t.name, status: t.status === 'notRun' ? 'not_run' : t.status, httpReport: t.httpReport, external: t.external } });
    body.sort((a, b) => a.segment - b.segment);
    const shown = task.compaction ? (task.phase === 'betweenSteps' || task.phase === 'succeeded' ? [{ id:'compact',kind:'compaction' }] : []) : body;
    const parts = projectRequests(shown, trace.requests, row.usage && usageSegment(row.usage)) as TaskPart[];
    for (const diagnostic of notices(row)) {
      parts.push({ id: diagnostic.id, kind: 'text', text: diagnostic.text, notice: true });
    }
    const key = `cli-reply-${task.anchorId}`;
    const message = taskProjection(tasks.get(key), { projectId: view.projectId, itemId: task.itemId, queueId: task.queueId,
      anchorId: task.anchorId, phase: task.phase, viewRevision: task.viewRevision, elapsedMs: task.elapsedMs, truncated: task.truncated,
      executionId: trace.executionId, createdAt: row.createdAt }, parts);
    // Projection-only evidence comes from the verified open view, never a
    // live text delta or a saved, caller-supplied phase hint.
    if (view.state === 'open' && message.taskView.viewRevision === task.viewRevision) {
      const {queue} = view, head = queue.items[0];
      const tail = row.clearTail, aliases = message.taskView.executionAliases;
      if (task.phase === 'cleared' && !queue.items.some(i=>i.itemId===task.itemId) &&
          alignedClear(aliases,{...message.taskView,clearTail:tail,clearGaps:row.clearGaps})) {
        if (tail) message.taskView.clearTail = [...tail];
        else message.taskView.clearGaps = row.clearGaps;
      }
      const link = row.reviewSuccessor;
      if (queue.paused && Number.isSafeInteger(queue.version) && queue.version > 0 && generation &&
          head?.itemId===task.itemId && head.displayAnchor===task.anchorId && head.displayTurn &&
          head.displayTurn * 1_000_000 > task.viewRevision && task.viewRevision % 1_000_000===999_999) {
        if (task.phase==='review' && head.state==='unknown' && link?.format===1 && link.generation===generation &&
            link.turn===head.displayTurn && link.executionId && link.executionId===head.executionId && !aliases.includes(link.executionId)) {
          message.taskView.phaseLink = link;
        } else if (task.phase==='paused' && decision && !aliases.includes(decision.executionId)) {
          message.taskView.phaseLink = decision;
        }
        if (message.taskView.phaseLink) message.taskView.phaseVersion = queue.version;
      }
      if (task.phase === 'paused' && queue.paused && Number.isSafeInteger(queue.version) && queue.version > 0 &&
          head?.itemId === task.itemId && head.state === 'waiting' && !head.executionId && head.displayAnchor === task.anchorId &&
          head.displayTurn && (task.viewRevision === head.displayTurn * 1_000_000 + 999_999 ||
            links?.some(k=>k.executionId===trace.executionId && task.viewRevision===k.turn*1_000_000+999_999))) message.taskView.phaseVersion = queue.version;
    }
    if (task.compaction && trace.executionId === task.anchorId) maintenance.add(key);
    tasks.set(key, message);
    if (!positions.has(key)) positions.set(key, rows.length);
    rows[positions.get(key)!] = message;
  }
  if (!maintenance.size) return { rows, tasks };
  // A maintenance record can precede the user event. Defer its merged reply
  // until the real prompt appears; retain the alias for live handoff only.
  const deferred = new Map<string, TaskMessage>();
  const result: (T | TaskMessage)[] = [];
  const shown = new Set<string>();
  for (const row of rows) {
    const task = tasks.get(row.id);
    const prompt = task && `cli-user-${task.taskView.anchorId}`;
    if (task && prompt && maintenance.has(row.id) && !shown.has(prompt)) {
      deferred.set(prompt, task);
      continue;
    }
    result.push(row);
    shown.add(row.id);
    const pending = deferred.get(row.id);
    if (pending) result.push(pending);
  }
  return { rows: result, tasks };
}
