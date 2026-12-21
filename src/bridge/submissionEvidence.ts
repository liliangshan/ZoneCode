import type { Execution, RuntimeState } from '../shell/projects';
import type { AreaView } from './storage';
import { matchesKept, scopedDecisions } from './reviewEvidence';

type View = Extract<AreaView, {state:'open'}>;
export type Receipt = Pick<Execution, 'projectId'|'chatArea'|'generation'> & {
  kind?: 'saved'|'claimed'|'written'; execution: Execution|null; queueId:string;
  submissionId:string; draftRevision:number; itemId:string; version:number;
  observedVersion?:number;
  disposition?:'waiting'|'active'|'unknown'|'reviewed'|'removed'|'cleared'|'settled'|'unresolved';
};

// Window-local identity only. The iframe owns the actual draft and File objects.
export type PendingSend = Pick<Receipt,'projectId'|'chatArea'|'generation'|'queueId'|'submissionId'|'draftRevision'> & {
  mount:symbol; before:number; command:boolean; manual:boolean; warned?:boolean;
  itemId?:string; execution?:Execution; version?:number; waitingAt?:number;
  pause?:'manual'|'attachment'|'failed'|'restarted'|'stopped'|'noProgress'; revision?:number;
  workflow?:boolean; contextGeneration?:number;
  flowHold?:{generation:number; stepId:string|null; done:number; retriesUsed:number};
};
export type SendLedger = Map<string, PendingSend>;
export const submissionKey = (v:View) => `${v.projectId}:${v.chatArea}:${v.queue.queueId}`;
const positive = (n:number) => Number.isSafeInteger(n) && n>0;

/** A pause is a disposition of this head, not permission to run it. */
function waitingPause(q:View['queue']) {
  const head=q.items[0];
  if (!head || head.state!=='waiting' || !positive(head.revision) || head.executionId!=null ||
      head.claimGeneration!=null || head.directOnly || head.imageTaskId || head.flowStatus?.requiresReview) return;
  if (q.paused==='attachment') return head.failureReason==='attachment' && !head.taskFlow ? q.paused : undefined;
  if (head.failureReason==='attachment') return;
  if (q.paused==='stopped' || q.paused==='noProgress') {
    const c=head.flowStatus, done=head.flowDone;
    if (head.taskFlow!==true || head.autoCompacting || head.attachments.length || !c || c.requiresReview!==false ||
        c.remainingMs!=null || !Number.isSafeInteger(c.retriesUsed) || c.retriesUsed<0 || c.retriesUsed>3 ||
        done===undefined || !Number.isSafeInteger(done) || done<0 ||
        q.items.some((row,i)=>i>0 && (row.itemId===head.itemId || row.executionId!=null || row.claimGeneration!=null ||
          row.state==='unknown' || row.state==='running' || row.state==='dispatching' || row.flowStatus?.requiresReview))) return;
    // An interrupted plan creation has no task ID yet. A spent step always does.
    if (!head.plan) return q.paused==='stopped' && done===0 && c.stepId===null && c.reason==='hold' && c.retriesUsed===0
      ? q.paused : undefined;
    const step=head.plan.tasks[done];
    if (!step || !step.id?.trim() || step.id!==c.stepId || !['pending','in_progress'].includes(step.status)) return;
    if (q.paused==='stopped' ? c.reason==='hold' : c.reason==='exhausted' && c.retriesUsed===3) return q.paused;
    return;
  }
  if (q.paused==='manual' || q.paused==='failed' || q.paused==='restarted') return q.paused;
}

function flowOwner(p:PendingSend, v:View, runtime:RuntimeState) {
  return p.workflow===true && !p.manual && !p.command && !p.execution && runtime.status==='idle' &&
    !runtime.execution && runtime.outcome!=='unknown' && runtime.queueVersion===v.queue.version &&
    runtime.conversationId===p.queueId && Number.isSafeInteger(p.contextGeneration) && p.contextGeneration===runtime.contextGeneration &&
    p.contextGeneration===v.imageContext;
}

export function matchesWaitingHead(p:PendingSend, q:View['queue']) {
  const h=q.items[0], hold=p.flowHold;
  if (!h || p.queueId!==q.queueId || p.waitingAt!==q.version || p.itemId!==h.itemId ||
      p.revision!==h.revision || !p.pause || p.pause!==waitingPause(q)) return false;
  if (p.pause!=='stopped' && p.pause!=='noProgress') return true;
  return !!hold && !p.execution && hold.stepId===h.flowStatus?.stepId && hold.done===h.flowDone &&
    hold.retriesUsed===h.flowStatus.retriesUsed;
}

export function canManageWaiting(p:PendingSend, v:View, runtime:RuntimeState) {
  return matchesWaitingHead(p,v.queue) && (!p.flowHold ||
    (p.flowHold.generation===runtime.generation && flowOwner(p,v,runtime)));
}

/** Never use the current process generation as the original submission generation. */
export function matchesSend(p:PendingSend, r:Receipt|null, current:number): r is Receipt {
  if (!r || r.projectId!==p.projectId || r.chatArea!==p.chatArea || r.queueId!==p.queueId ||
      r.generation!==p.generation || r.submissionId!==p.submissionId || r.draftRevision!==p.draftRevision ||
      typeof r.itemId!=='string' || !r.itemId || (p.itemId && p.itemId!==r.itemId) ||
      !positive(r.version) || r.version<=p.before || r.version<(p.version??0) ||
      (p.command ? !r.execution || !['claimed','written'].includes(r.kind??'') : r.kind!==undefined && r.kind!=='saved')) return false;
  const e = r.execution;
  if (e!==null && (!e || e.projectId!==p.projectId || e.chatArea!==p.chatArea || !positive(e.generation) ||
      e.generation<p.generation || e.generation>current || (p.command && e.generation!==p.generation) ||
      typeof e.executionId!=='string' || !e.executionId)) return false;
  return !p.execution || (p.execution.executionId===e?.executionId && p.execution.generation===e.generation);
}

/** A missing row alone proves nothing. Old desktop replies are usable only
 * for a normal timeout in the same generation with the matching live row. */
export function reconcileSend(p:PendingSend, r:Receipt|null, v:View, runtime:RuntimeState) {
  const q=v.queue, replaced=runtime.generation>p.generation;
  if (v.queuePending || q.queueId!==p.queueId || v.projectId!==p.projectId || v.chatArea!==p.chatArea ||
      runtime.projectId!==p.projectId || runtime.chatArea!==p.chatArea || runtime.failure || runtime.recoveryPending ||
      !runtime.executionReady || !positive(runtime.generation) || !positive(p.generation) || runtime.generation<p.generation ||
      !positive(q.version) || !positive(p.before) || q.version<p.before || (runtime.queueVersion??0)>q.version ||
      ((replaced || runtime.conversationId) && runtime.conversationId!==p.queueId)) return;
  if (r===null) {
    // Only a successful native lookup can return null. Even that is provisional
    // while the original writer could still append, or any positive evidence exists.
    if (!replaced || runtime.queueVersion!==q.version || (runtime.status!=='idle' && runtime.status!=='running') ||
        p.itemId || p.execution || p.version!==undefined || p.waitingAt!==undefined ||
        q.items.some(i=>i.itemId===p.submissionId || ('submissionId' in i && i.submissionId===p.submissionId)) ||
        v.reviewDecision?.submissionId===p.submissionId || v.reviewDecisions?.some(d=>d.submissionId===p.submissionId)) return;
    return 'release';
  }
  // A kept step retires its physical owner. Only the native decision for that
  // exact owner can explain why the receipt no longer carries an execution.
  const retired = p.execution && r?.execution===null && r.disposition==='waiting' && !p.command
    ? scopedDecisions(v).find(d=>d.submissionId===p.submissionId && d.itemId===p.itemId &&
        d.executionId===p.execution?.executionId && d.generation===p.execution.generation &&
        d.version>(p.version??p.before) && matchesKept(q,d)) : undefined;
  if (!matchesSend(retired?{...p,execution:undefined}:p,r,runtime.generation) || (replaced && !r.kind)) return;
  const e=r.execution;
  const legacy = r.disposition===undefined && r.observedVersion===undefined && runtime.generation===p.generation;
  if (r.version>q.version || (!legacy && r.observedVersion!==q.version)) return;
  // A matching index can prove existence even when its disposition is not
  // actionable. Never let a later miss erase that fact across remounts.
  p.itemId=r.itemId; p.version=r.version;
  const rows=q.items.filter(i=>i.itemId===r.itemId);
  if (rows.length>1) return;
  const row=rows[0];
  if (row && ((row.executionId??null)!==(e?.executionId??null) ||
      (row.claimGeneration!=null && row.claimGeneration!==e?.generation))) return;
  const status=legacy && row ? row.state==='running'||row.state==='dispatching'?'active':row.state : r.disposition;
  if (status==='reviewed') {
    if (!row && e && scopedDecisions(v).some(d=>d.itemId===r.itemId && d.submissionId===p.submissionId &&
        d.executionId===e.executionId && d.generation===e.generation && d.action!=='retryStep' && d.version>r.version)) return 'release';
    return;
  }
  if (status==='removed'||status==='cleared') {
    if (!row && !p.command && !e && q.version>r.version) return 'release';
    return;
  }
  if (status==='waiting' && !e && row && (row.state==='waiting'||row.state==='editing')) {
    if (retired) return 'release';
    if (row!==q.items[0]) return 'accept';
    if (!replaced && q.paused!=='manual') return 'accept';
    const pause=waitingPause(q);
    if (!pause || (replaced && (runtime.status!=='idle' || runtime.queueVersion!==q.version))) return;
    if (pause==='stopped' || pause==='noProgress') {
      if (!flowOwner(p,v,runtime) || !row.flowStatus || row.flowDone===undefined) return;
      p.flowHold={generation:runtime.generation,stepId:row.flowStatus.stepId,done:row.flowDone,retriesUsed:row.flowStatus.retriesUsed};
    } else p.flowHold=undefined;
    p.waitingAt=q.version; p.pause=pause; p.revision=row.revision;
  } else if (status==='unknown' && e && row?.state==='unknown' && row===q.items[0] && q.paused) {
    p.execution=e;
  } else if (e && ((status==='active' && e.generation===runtime.generation && row===q.items[0] && row &&
      ['running','dispatching'].includes(row.state)) || (status==='settled' && !row))) {
    if (!p.command || r.kind==='written') return 'accept';
    p.execution=e;
  } else return;
  return 'held';
}
