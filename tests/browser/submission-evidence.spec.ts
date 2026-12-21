import { expect, test } from '@playwright/test';
import { matchesWaitingHead, reconcileSend, type PendingSend, type Receipt } from '../../src/bridge/submissionEvidence';
import type { AreaView } from '../../src/bridge/storage';
import type { RuntimeState } from '../../src/shell/projects';

const scope = {projectId:'p',chatArea:'main' as const};
const original = {...scope,queueId:'queue',generation:2,submissionId:'original',draftRevision:1};
const pending:PendingSend = {...original,mount:Symbol(),before:5,command:false,manual:false};
const next:RuntimeState = {...scope,generation:3,queueVersion:7,executionReady:true,status:'idle',conversationId:'queue',cwd:null,pid:null,failure:null};
const open:Extract<AreaView,{state:'open'}> = {...scope,state:'open',draft:{text:'',attachments:[]},messages:[],queue:{queueId:'queue',version:7,paused:null,items:[]}};
const saved:Receipt = {...original,kind:'saved',version:6,itemId:'first',execution:null,observedVersion:7,disposition:'waiting'};
const first = {itemId:'first',state:'waiting' as const,revision:1,sequence:1,text:'fixture',attachments:[]};

for(const paused of ['stopped','noProgress'] as const) {
  test(`Z43 ${paused} confirms only the original unclaimed workflow step`,()=>{
    const send={...pending,workflow:true,contextGeneration:4};
    const runtime={...next,contextGeneration:4};
    const plan={title:'test',summary:'',tasks:[{id:'step',title:'test',description:'',status:'pending' as const}]};
    const status={stepId:'step',reason:paused==='stopped'?'hold' as const:'exhausted' as const,
      retriesUsed:paused==='stopped'?1:3,requiresReview:false};
    const row={...first,taskFlow:true,flowDone:0,flowStatus:status,plan};
    const view={...open,imageContext:4,queue:{...open.queue,paused,items:[row]}};
    const proof={...send};
    expect(reconcileSend({...send},saved,view,{...runtime,generation:2})).toBe('accept');
    expect(reconcileSend(proof,saved,view,runtime)).toBe('held');
    expect(matchesWaitingHead(proof,view.queue)).toBe(true);
    const execution={...scope,generation:2,executionId:'prior'};
    for(const mismatch of [{execution},{command:true},{workflow:false},{manual:true},{contextGeneration:3},
      {itemId:'other'},{draftRevision:2},{projectId:'other'},{submissionId:'other'}]){
      expect(reconcileSend({...send,...mismatch},saved,view,runtime)).toBeUndefined();
    }
    for(const mismatch of [{generation:1},{status:'running' as const},{executionReady:false},{recoveryPending:true},
      {queueVersion:6},{queueVersion:8},{conversationId:'other'},{contextGeneration:5},{outcome:'unknown' as const}]){
      expect(reconcileSend({...send},saved,view,{...runtime,...mismatch})).toBeUndefined();
    }
    for(const mismatch of [{generation:3},{observedVersion:6},{observedVersion:undefined},{draftRevision:2},
      {chatArea:'parallel' as const},{itemId:'other'},{projectId:'other'},{submissionId:'other'},
      {queueId:'elsewhere'},{kind:undefined},{execution},{disposition:'unknown' as const}]){
      expect(reconcileSend({...send},{...saved,...mismatch},view,runtime)).toBeUndefined();
    }
    for(const mismatch of [{queuePending:true},{imageContext:5}]){
      expect(reconcileSend({...send},saved,{...view,...mismatch},runtime)).toBeUndefined();
    }
    const check=(items:typeof open.queue.items)=>{
      const queue={...view.queue,items};
      expect(reconcileSend({...send},saved,{...view,queue},runtime)).toBeUndefined();
      expect(matchesWaitingHead(proof,queue)).toBe(false);
    };
    for(const mismatch of [{taskFlow:false},{taskFlow:undefined},{directOnly:true},{autoCompacting:true},
      {state:'unknown' as const},{state:'editing' as const},{claimGeneration:2},{executionId:'old'},
      {failureReason:'attachment' as const},{imageTaskId:'image'},{revision:0},{flowDone:undefined},{flowDone:1},
      {plan:undefined},{flowStatus:undefined}])check([{...row,...mismatch}]);
    for(const mismatch of [{requiresReview:true},{reason:'review' as const},{stepId:'wrong'},{stepId:null},
      {retriesUsed:4},{retriesUsed:-1},{retriesUsed:0.5},{remainingMs:1}])check([{...row,flowStatus:{...status,...mismatch}}]);
    if(paused==='noProgress')check([{...row,flowStatus:{...status,retriesUsed:2}}]);
    check([row,row]);check([row,{...first,itemId:'other',state:'unknown'}]);
    const other={...row,flowStatus:{...status,stepId:'other'},plan:{...plan,tasks:[{...plan.tasks[0]!,id:'other'}]}};
    expect(matchesWaitingHead(proof,{...view.queue,items:[other]})).toBe(false);
    expect(matchesWaitingHead(proof,{...view.queue,items:[{...row,revision:2}]})).toBe(false);
    expect(reconcileSend({...send},saved,{...view,queue:{...view.queue,paused:'cancelled'}},runtime)).toBeUndefined();
    const planning={...row,plan:undefined,flowStatus:{...status,stepId:null,retriesUsed:0}};
    expect(reconcileSend({...send},saved,{...view,queue:{...view.queue,items:[planning]}},runtime))
      .toBe(paused==='stopped'?'held':undefined);
  });
}

test('Z26 R-H3 only a confirmed, unclaimed paused head permits explicit management',()=>{
  for(const paused of ['attachment','failed','restarted']) {
    const row = {...first,...(paused==='attachment'?{failureReason:'attachment' as const}:{})};
    const v = {...open,queue:{...open.queue,paused,items:[row]}};
    const p = {...pending};
    expect(reconcileSend(p,saved,v,next)).toBe('held');
    expect(p).toMatchObject({itemId:'first',waitingAt:7});
    for(const bad of [{generation:3},{chatArea:'parallel' as const},{kind:undefined},{observedVersion:6},{draftRevision:2}]) {
      expect(reconcileSend({...pending},{...saved,...bad},v,next)).toBeUndefined();
    }
    for(const bad of [{claimGeneration:2},{executionId:'other'},{revision:0},{directOnly:true},{state:'unknown' as const},
      {failureReason:paused==='attachment'?undefined:'attachment' as const}]) {
      const queue = {...v.queue,items:[{...row,...bad}]};
      expect(reconcileSend({...pending},saved,{...v,queue},next)).toBeUndefined();
    }
    for(const reason of [null,'unknown','untracked','other']) {
      expect(reconcileSend({...pending},saved,{...v,queue:{...v.queue,paused:reason}},next)).toBeUndefined();
    }
    expect(reconcileSend({...pending},saved,v,{...next,conversationId:undefined})).toBeUndefined();
    expect(reconcileSend({...pending},saved,{...v,queuePending:true},next)).toBeUndefined();
  }
});

test('Z26 R-H3 absence requires a retired sender, same confirmed queue and no positive evidence',()=>{
  const miss = (p:Partial<PendingSend>={}, runtime:Partial<RuntimeState>={}, view:Partial<typeof open>={}) =>
    reconcileSend({...pending,...p},null,{...open,...view},{...next,...runtime});
  for(const bad of [{generation:2},{generation:1},{generation:NaN},{generation:3.5},{conversationId:null},{conversationId:'other'},
    {queueVersion:undefined},{queueVersion:8},{queueVersion:6},{executionReady:false},{failure:'exited' as const},{recoveryPending:true},
    {chatArea:'parallel' as const},{projectId:'other'},{status:'starting' as const}]) expect(miss({},bad)).toBeUndefined();
  for(const bad of [{before:8},{generation:0},{itemId:'first'},{version:6},{waitingAt:7},
    {execution:{...scope,generation:2,executionId:'old'}}]) expect(miss(bad)).toBeUndefined();
  const conflict={...first,submissionId:pending.submissionId};
  for(const bad of [{queuePending:true},{chatArea:'parallel' as const},{projectId:'other'},
    {queue:{...open.queue,queueId:'other'}},{queue:{...open.queue,items:[conflict]}},
    {queue:{...open.queue,items:[{...first,itemId:pending.submissionId}]}},
    {reviewDecisions:[{...original,format:1 as const,version:7,itemId:'first',executionId:'old',action:'review' as const}]}]) {
    expect(miss({},{},bad)).toBeUndefined();
  }
  expect(miss()).toBe('release');
  expect(miss({before:7,command:true})).toBe('release');
  expect(miss({},{},{queue:{...open.queue,items:[first],paused:'manual'}})).toBe('release');
});

test('Z26 R-H3 a stale active owner or subsequent miss cannot retire a recorded submission',()=>{
  const p={...pending};
  const execution={...scope,generation:original.generation,executionId:'old'};
  const row={...first,state:'running' as const,executionId:execution.executionId};
  const v={...open,queue:{...open.queue,items:[row]}};
  // The desktop includes claimGeneration only for unknown heads. Never infer
  // ownership of this still-running row from the replacement process alone.
  expect(reconcileSend({...p},{...saved,execution,disposition:'active'},v,next)).toBeUndefined();
  expect(reconcileSend(p,{...saved,disposition:'unresolved'},open,next)).toBeUndefined();
  expect(reconcileSend(p,null,open,{...next,generation:4})).toBeUndefined();
  expect(reconcileSend(p,{...saved,disposition:'removed'},open,next)).toBe('release');
});

test('Z26 evidence: original generation, confirmed disposition and independent execution identity',()=>{
  const target={projectId:'p',chatArea:'main' as const};
  const ids={...target,queueId:'queue',generation:2,submissionId:'original',draftRevision:1};
  const send:PendingSend={...ids,mount:Symbol(),before:5,command:false,manual:false};
  const receipt:Receipt={...ids,kind:'saved',version:6,itemId:'first',execution:null,observedVersion:7,disposition:'waiting'};
  const runtime:RuntimeState={...target,generation:3,queueVersion:7,executionReady:true,status:'idle',conversationId:'queue',cwd:null,pid:null,failure:null};
  const row={itemId:'first',state:'waiting' as const,revision:1,sequence:1,text:'fixture',attachments:[]};
  const view:Extract<AreaView,{state:'open'}>={...target,state:'open',draft:{text:'',attachments:[]},messages:[],queue:{queueId:'queue',version:7,paused:'manual',items:[row]}};
  expect(reconcileSend(send,receipt,view,runtime)).toBe('held');
  expect(send.waitingAt).toBe(7);
  // A confirmed tail cannot take responsibility for an earlier hold. Its
  // ordinary save resolves the send, not the queue's independent pause.
  const prior={...row,itemId:'prior',sequence:1};
  const tail={...row,sequence:2};
  expect(reconcileSend({...send},receipt,{...view,queue:{...view.queue,items:[prior,tail]}},runtime)).toBe('accept');
  const removed:Receipt={...receipt,disposition:'removed',observedVersion:8};
  expect(reconcileSend(send,removed,view,runtime)).toBeUndefined();
  view.queue.version=8;view.queue.items=[];runtime.queueVersion=8;
  for(const bad of [{generation:3},{draftRevision:2},{itemId:'other'},{submissionId:'other'},
    {queueId:'other'},{projectId:'other'},{chatArea:'parallel' as const},{version:5},{observedVersion:7},
    {disposition:undefined,observedVersion:undefined},{disposition:'unresolved' as const}]) {
    expect(reconcileSend(send,{...removed,...bad},view,runtime)).toBeUndefined();
  }
  expect(reconcileSend(send,removed,{...view,queuePending:true},runtime)).toBeUndefined();
  expect(reconcileSend(send,removed,view,runtime)).toBe('release');
  const execution={...target,generation:3,executionId:'now'};
  const resumed:Receipt={...removed,execution,disposition:'active'};
  view.queue.items=[{...row,state:'running',executionId:'now',claimGeneration:3}];
  expect(reconcileSend(send,resumed,view,runtime)).toBe('accept');
  expect(reconcileSend(send,{...resumed,execution:{...execution,generation:2}},view,runtime)).toBeUndefined();
  expect(reconcileSend({...send,command:true},{...resumed,kind:'written'},view,runtime)).toBeUndefined();
  expect(reconcileSend(send,resumed,{...view,queue:{...view.queue,items:[...view.queue.items,...view.queue.items]}},runtime)).toBeUndefined();
  const held={...send,execution};
  view.queue.items=[{...row,displayAnchor:'anchor',displayTurn:1,flowDone:0,revision:3}];
  const kept={...receipt,observedVersion:8};
  expect(reconcileSend(held,kept,view,runtime)).toBeUndefined();
  view.reviewDecisions=[{...target,format:1,queueId:'queue',action:'retryStep',version:8,generation:3,itemId:'first',
    executionId:'now',submissionId:'original',anchorId:'anchor',turn:1,flowDone:0,stepId:null}];
  expect(reconcileSend(held,kept,view,runtime)).toBe('release');
  view.reviewDecisions[0]!.executionId='other';
  expect(reconcileSend(held,kept,view,runtime)).toBeUndefined();
});
