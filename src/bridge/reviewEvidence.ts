import type { AreaView, ReviewDecision, PhaseLink } from './storage';
import type { RuntimeState } from '../shell/projects';

type Open = Extract<AreaView,{state:'open'}>;
export type Item = Open['queue']['items'][number];
const positive = (v:unknown): v is number => Number.isSafeInteger(v) && Number(v)>0;
const id = (s:unknown):s is string => typeof s==='string' && !!s.trim() && s!=='00000000-0000-0000-0000-000000000000';
const common=new Set(['format','projectId','chatArea','queueId','itemId','submissionId','executionId','generation','version','action']);
const step=new Set([...common,'turn','anchorId','stepId','flowDone']);

/** Validate the native sequence as delivered. Sorting, dropping invalid entries
 * or falling back to the compatibility field would hide contradictory facts. */
export function scopedDecisions(view:Open):ReviewDecision[] {
  if (view.queuePending) return [];
  const one=view.reviewDecision, list=view.reviewDecisions??(one?[one]:[]);
  if(!Array.isArray(list)) return [];
  let version=0, match:ReviewDecision|undefined;
  const seen=new Set<string>();
  const byItem=new Map<string,ReviewDecision>();
  const submissions=new Map<string,string>();
  for(const d of list){
    if(!d || d.format!==1 || d.projectId!==view.projectId || d.chatArea!==view.chatArea || d.queueId!==view.queue.queueId ||
       !id(d.itemId) || !id(d.executionId) || (view.reviewDecisions!==undefined && !id(d.submissionId)) ||
       !positive(d.generation) || !positive(d.version) || d.version<=version || d.version>view.queue.version || seen.has(d.executionId)) return [];
    const keep=d.action==='retryStep';
    if(Object.keys(d).some(k=>!(keep?step:common).has(k)) || (keep ?
      !id(d.anchorId)|| !positive(d.turn) || d.turn>1_000_000 || !Object.hasOwn(d,'flowDone') || !Object.hasOwn(d,'stepId') ||
      (d.flowDone!=null && (!Number.isSafeInteger(d.flowDone)||d.flowDone<0)) ||
      (d.stepId!=null && !id(d.stepId)) : d.action!=='review' && d.action!=='stop')) return [];
    const prior=byItem.get(d.itemId);
    if (prior && (prior.action!=='retryStep' || prior.submissionId!==d.submissionId ||
        (keep && (d.anchorId!==prior.anchorId || d.turn! <= prior.turn!)))) return [];
    if (d.submissionId) {
      const item = submissions.get(d.submissionId);
      if (item && item!==d.itemId) return [];
      submissions.set(d.submissionId,d.itemId);
    }
    byItem.set(d.itemId,d);
    seen.add(d.executionId);version=d.version;
    // A prior retry is historical, not the compatibility view's current disposition.
    if(!keep || matchesKept(view.queue,d))match=d;
  }
  if(one && view.reviewDecisions!==undefined){
    if(!match || Object.keys(match).some(key=>key!=='submissionId' && !Object.hasOwn(one,key)) ||
       Object.entries(one).some(([key,value])=>Reflect.get(match,key)!==value))return [];
  }
  return list;
}

export function matchesKept(q:Open['queue'], d:ReviewDecision){
  const h=q.items[0];
  return d.action==='retryStep' && q.paused==='manual' && h?.state==='waiting' && h.executionId==null &&
    h.itemId===d.itemId && h.displayAnchor===d.anchorId && h.displayTurn===d.turn &&
    (h.flowDone??null)===(d.flowDone??null) && (h.flowStatus?.stepId??null)===(d.stepId??null);
}

/** A decision only retires the named claim. New work, the process, transport
 * and draft ownership are independently gated by the caller. */
export function confirmsDisposition(view:Open, runtime:RuntimeState, original:{executionId:string;generation:number;queueId:string;
  version:number;itemId:string;anchor?:string;turn?:number;item?:Item;position?:{flowDone:number|null;stepId:string|null}}) {
  const q=view.queue, d=scopedDecisions(view).find(v=>v.executionId===original.executionId);
  if(!d || d.itemId!==original.itemId || d.queueId!==original.queueId || d.generation!==original.generation ||
    d.version<=original.version || (original.item && d.version!==original.version+1) ||
    runtime.projectId!==view.projectId || runtime.chatArea!==view.chatArea || !positive(runtime.generation) || runtime.generation<original.generation ||
    runtime.conversationId!==q.queueId || runtime.queueVersion!==q.version || runtime.recoveryPending || runtime.failure || !runtime.executionReady ||
    runtime.execution?.executionId===d.executionId || q.items.some(i=>i.executionId===d.executionId)) return false;
  const head=q.items[0], active=runtime.execution;
  if(active && (active.generation!==runtime.generation || active.projectId!==view.projectId || active.chatArea!==view.chatArea)) return false;
  // runtime_states keeps the last completed execution for the idle status
  // line. It isn't an owner once its outcome is terminal and its claim is gone.
  const completed=active && runtime.status==='idle' &&
    (runtime.outcome==='succeeded' || runtime.outcome==='failed' || runtime.outcome==='cancelled') &&
    !q.items.some(i=>i.executionId===active.executionId);
  if(active && !completed) {
    if(head?.executionId!==active.executionId || !(runtime.status==='running' && ['running','dispatching'].includes(head.state) ||
       runtime.outcome==='unknown' && head.state==='unknown' && !!q.paused)) return false;
  } else if(runtime.status==='running' || head?.state==='running' || head?.state==='dispatching')return false;
  if(d.action!=='retryStep')return !q.items.some(i=>i.itemId===d.itemId) && (d.action==='review'||d.version<q.version||q.paused==='manual');
  const prior=original.position ?? (original.item && {flowDone:original.item.flowDone??null,stepId:original.item.flowStatus?.stepId??null});
  return matchesKept(q,d) && (!original.anchor || d.anchorId===original.anchor) && (!original.turn || d.turn===original.turn) &&
    (!prior || (prior.flowDone===(d.flowDone??null) && prior.stepId===(d.stepId??null)));
}

/** Only display identities, never the submission or an actionable queue command. */
export function keptSteps(view: AreaView, generation?:number):PhaseLink[]|undefined {
  if(view.state!=='open'||!positive(generation))return;
  const q=view.queue,h=q.items[0],list=scopedDecisions(view);
  if(!h || !list.some(d=>matchesKept(q,d) && d.generation<=generation))return;
  const steps:PhaseLink[]=[];
  for(const d of list){
    if(d.action!=='retryStep'||d.itemId!==h.itemId||d.anchorId!==h.displayAnchor||!d.turn||d.generation>generation)continue;
    if(d.turn>(h.displayTurn??0)||d.turn<=(steps.at(-1)?.turn??0)||steps.length>=4096)return;
    steps.push({format:1,executionId:d.executionId,generation:d.generation,turn:d.turn});
  }
  return steps.length?steps:undefined;
}
