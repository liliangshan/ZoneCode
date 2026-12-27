import { expect, type Page } from '@playwright/test';

/** Exercise the real iframe and Tauri Channel serializer with a local, ordered IPC fixture. */
export async function desktop(page: Page, language?: string) {
  const errors: string[] = [];
  page.on('pageerror', e => errors.push(e.message));
  await page.addInitScript((language) => {
    if (window !== top) return;
    const projectId = '9968a701-c8a9-4010-804d-606c19e184ef';
    const providerId = 'a8e12a56-5777-44cd-a24c-213cfdb53bcc';
    const revision = crypto.randomUUID();
    const queueId = crypto.randomUUID();
    let owner = { projectId, chatArea: 'main', executionId: crypto.randomUUID(), generation: 3 };
    let anchorId = owner.executionId;
    let version=1;
    const probeState=()=>Reflect.get(window,'probe');
    let displayTurn = 1;
    const calls: { command: string; args: any }[] = [];
    const log: any[] = [];
    // Keep the native projection separate from the live channel. A remounted
    // iframe can only recover the assistant reply from load_area.
    const messages: any[] = [];
    let channel: any, receipt: any, resolve: (() => void) | undefined;
    let outcome: string | undefined, reject = false, delay = false, invalid = false;
    const waiting = new Map<string, string>();
    const state = () => [{ projectId, chatArea: 'main', generation: owner.generation, pid: 123, cwd: '/work/site', executionReady: !probeState()?.failed, contextLost: !!probeState()?.contextLost, failure: probeState()?.failed?'exited':null,
      recoveryPending:probeState()?.unconfirmed===true, conversationId:queueId, retired:probeState()?.retired,
      queueVersion: probeState()?.unconfirmed && (probeState().checkpointSync || probeState().reviewSync || probeState().barrier || probeState().pendingFinal || probeState().recoverHeld) && receipt ? receipt.version-1 :
        receipt?.imageTaskId || probeState()?.loss ? receipt?.version : undefined,
      status: probeState()?.failed?'failed':receipt && !outcome && (!probeState().external || probeState().nextRunning) && !probeState().reviewed ? 'running' : 'idle', execution: receipt?.execution, outcome, waitingFor: waiting.values().next().value }];
    /** Supply native-shape packets only after the test has observed the corresponding visible state. */
    function push(event: any, foreign = false) {
      const activity = event.sample ? { ...owner, itemId:receipt.itemId, queueId, activitySeq:event.sample, clockRevision:1,
        lastModelResponseAtMs:1797392700000 + event.sample - 1, elapsedMs:event.sample, counting:true } : undefined;
      const packet = { activity, owner: foreign ? { ...owner, chatArea: 'parallel' } : owner, sequence: log.length + 1, modelRequestId: event.modelRequestId, event };
      if (!foreign) {
        log.push(packet);
        if (['question','permission'].includes(event.type)) waiting.set(event.requestId, event.type);
        if (event.type === 'closed') waiting.delete(event.requestId);
        if (event.type === 'terminal') {
          outcome = event.outcome; waiting.clear();
          if(probeState().loss || outcome==='cancelled') receipt.version=++version;
          const usage = [...log].reverse().find(packet => packet.event.type === 'usage')?.event;
          const issue = log.find(packet => packet.event.type === 'relayIssue')?.event;
          if (structure()) {
            const spans = log.filter(p=>p.event.type==='text').map(p=>({segment:p.event.segment,modelRequestId:p.modelRequestId,text:p.event.delta}));
            const tools = log.filter(p=>p.event.type==='tool').map(({event:e})=>{
              const result=log.find(p=>p.event.type==='toolResult' && p.event.id===e.id && p.event.segment===e.segment);
              const external=[...log].reverse().find(p=>p.event.type==='external' && p.event.id===e.id)?.event;
              return {segment:e.segment,...(external && {external:{service:external.service,tool:external.tool}}),name:e.name,modelRequestId:e.modelRequestId,callId:e.id,
                status:['notRun','unknown'].includes(external?.state)?external.state:!result?'pending':result.event.failed?'failed':'success'};
            });
            const task={itemId:receipt.itemId,queueId,anchorId,compaction:!!probeState().maintenance && displayTurn===1,viewRevision:displayTurn*1_000_000+999_999,phase:log.find(p=>p.event.type==='taskState')?.event.phase ?? 'review',elapsedMs:73000,tools,
              thinking:[...new Set(log.filter(p=>p.event.type==='thinking').map(p=>p.event.segment))].map(segment=>({segment,modelRequestId:log.find(p=>p.event.segment===segment)?.modelRequestId,
                text:log.filter(p=>p.event.type==='thinking' && p.event.segment===segment).map(p=>p.event.delta).join('')}))};
            const diagnostics=issue?[{id:`relay-${outcome}`,kind:'text',text:issue.code}]:[];
            const requests=[...new Map(log.filter(p=>p.event.type==='request').map(p=>[p.modelRequestId,p.event.request])).values()];
            if (displayTurn===(probeState().maintenance?2:1) && !receipt.imageTaskId) messages.push({id:`cli-user-${anchorId}`,role:'user',createdAt:probeState().submittedAtMs ?? Date.now(),segments:[{id:'body',kind:'text',text:probeState().maintenance?'编辑后 B\nnew.png':'测试任务'}]});
            messages.push({id:`cli-reply-${owner.executionId}`,role:'assistant',createdAt:log.find(p=>p.event.type==='taskState')?.event.completedAtMs ?? Date.now(),
              segments:[{id:'body',kind:'text',text:spans.map(s=>s.text).join('')},...diagnostics],
                usage:usage && {input:usage.input,output:usage.output,cached:usage.cached,cacheWrite:usage.cacheWrite},
                requestTrace:{format:1,executionId:owner.executionId,requests,spans,task,finalSegments:log.find(p=>p.event.type==='finalParts')?.event.segments ?? []}});
            const probe=probeState();
            if (probe.gap && outcome==='unknown' && (displayTurn===2 || (displayTurn===3 && probe.tailGap) || (displayTurn===1 && probe.firstGap))) {
              if (!probe.saveHeld) messages.pop();
              if (displayTurn!==3) probe.successorId=owner.executionId;
              else probe.thirdId=owner.executionId;
              if(messages.at(-1)?.requestTrace) messages.at(-1).requestTrace.task.phase='review';
            } else if (probeState().checkpointSync) {
              // The queue has been replaced but the slot has not confirmed it.
              probeState().parked=true;
              task.phase='betweenSteps';
            } else if (probeState().park && task.phase==='betweenSteps') {
              probeState().parked=true;
              probeState().pauseNow=()=>{task.phase='paused';receipt.version=++version;probeState().paused=true;};
            } else if (task.phase === 'betweenSteps' && probeState().successor) {
              const probe = probeState();
              const next = {...owner, executionId:crypto.randomUUID()};
              probe.successorId = next.executionId;
              probe.reviewVersion = ++version;
              task.phase='review';
              const reply=messages.at(-1);
              reply.reviewSuccessor={format:1,executionId:next.executionId,generation:next.generation,turn:displayTurn+1};
              if(probe.successor==='missing') delete reply.reviewSuccessor;
              if(probe.successor==='foreign') reply.reviewSuccessor.executionId=crypto.randomUUID();
              if(probe.successor==='generation') reply.reviewSuccessor.generation++;
              owner=next; receipt={...receipt,version,execution:next}; outcome='unknown'; displayTurn++;
              if (probe.saveHeld) {
                messages.push({id:`cli-reply-${next.executionId}`,role:'assistant',createdAt:Date.now(),segments:[{id:'body',kind:'text',text:'第二轮正文'}],
                  requestTrace:{format:1,executionId:next.executionId,requests:[],spans:[{segment:0,text:'第二轮正文'}],
                    task:{...task,viewRevision:2999999,tools:[]},finalSegments:[]}});
              }
            } else if (task.phase === 'betweenSteps' && !probeState().lostTicket) {
              displayTurn++; outcome=undefined; log.length=0;
              owner={...owner,executionId:crypto.randomUUID()};
              receipt={...receipt,version:++version,execution:owner};
            }
          } else if (issue) {
            messages.push({id:`cli-reply-${owner.executionId}`,role:'assistant',createdAt:Date.now(),segments:[
              {id:'body',kind:'text',text:log.filter(p=>p.event.type === 'text').map(p=>p.event.delta).join('')},
              {id:`relay-${outcome}`,kind:'text',text:issue.code},
            ]});
          } else if (log.some(p => p.event.type === 'request')) {
            const requests = new Map<string, any>();
            for (const {event:{request}} of log) if (request?.executionId === owner.executionId &&
              request.usageRevision > (requests.get(request.modelRequestId)?.usageRevision ?? -1)) requests.set(request.modelRequestId,request);
            const spans = log.filter(p => p.event.type === 'text').map(p => ({segment:p.event.segment,modelRequestId:p.modelRequestId,text:p.event.delta}));
            messages.push({id:`cli-reply-${owner.executionId}`,role:'assistant',createdAt:Date.now(),
              requestTrace:{format:1,executionId:owner.executionId,requests:Array.from(requests.values()),spans,finalSegments:log.find(p=>p.event.type==='finalParts')?.event.segments ?? []},
              segments:[{id:'body',kind:'text',text:spans.map(s=>s.text).join('')}]});
          } else if (usage) {
            const { input, output, cached, cacheWrite } = usage;
            const text = log.filter(packet => packet.event.type === 'text').map(packet => packet.event.delta).join('');
            messages.push({ id: `cli-reply-${owner.executionId}`, role: 'assistant', createdAt: Date.now(),
              segments: [{ id: 'body', kind: 'text', text }], usage: { input, output, cached, cacheWrite },
              ...(!text ? { outcome } : {}) });
          }
        }
      }
      channel?.onmessage(packet);
    }
    Object.defineProperty(navigator,'clipboard',{configurable:true,value:{writeText:async (text:string)=>{Reflect.get(window,'probe').copied=text;}}});
    function structure() { return Reflect.get(window,'probe')?.structured; }
    function deliverImage() {
      const taskId = crypto.randomUUID(), id = crypto.randomUUID();
      const scope = { projectId, chatArea: 'main', queueId, contextGeneration: 0 };
      messages.push({ id: `image-result-${taskId}`, role: 'user', createdAt: Date.now(),
        imageResult: { scope, taskId, model: 'local-image', size: '600x900', status: 'succeeded', images: [
          {id, format: 'png', bytes: 125, relativePath: `.LLSOAI/openapi-image-generation/images/${id}.png`},
        ] }, segments: [{id:'body',kind:'text',text:'saved result'}] });
      receipt = { itemId: crypto.randomUUID(), execution: owner, version: 3, imageTaskId: taskId };
    }
    Object.assign(window, { isTauri: true, probe: { push, calls, owner, deliverImage, release: () => resolve?.(), delay: () => { delay = true; },
      current:()=>owner, version:()=>version,
      silentHold:()=>{channel=undefined;push({type:'taskState',phase:'review'});push({type:'terminal',outcome:'unknown'});},
      pendingSuccess:()=>{
        Object.assign(probeState(),{failed:true,unconfirmed:true,pendingFinal:true});
        push({type:'terminal',outcome:'unknown'});
        const row=messages.at(-1);row.requestTrace.task.phase='succeeded';row.requestTrace.finalSegments=[0];row.committedItem=receipt.itemId;
      },
      laterReview:()=>{
        const p=probeState();p.elsewhere('review');const first=p.external;
        receipt.version=version+=4;
        p.external={...first,version,action:'stop',executionId:crypto.randomUUID(),itemId:crypto.randomUUID(),submissionId:crypto.randomUUID()};
        p.externalChanges++;p.decisions=[first,p.external];
      },
      appendTail:()=>{probeState().tailId=crypto.randomUUID();receipt.version=++version;},
      keepElsewhere:()=>{
        const p=probeState();
        if(!p.successorId || p.reviewed || outcome!=='unknown')throw 'not held';
        p.decisionGeneration=p.original??owner.generation;
        p.reviewed=true;receipt.version=++version;p.decisionVersion=version;
        p.externalChanges=(p.externalChanges??0)+1;
        outcome=undefined;receipt.execution=undefined;
        if(messages.at(-1)?.requestTrace){
          delete messages.at(-1).reviewSuccessor;
          messages.at(-1).requestTrace.task.phase='paused';
          if(p.saveHeld) messages.at(-1).reviewedAttempt=true;
        }
      },
      elsewhere:(action='review')=>{
        const p=probeState();if (p.external || outcome!=='unknown') throw 'not held';
        const old=channel, prior=owner, seq=log.length+1;
        p.lateUnknown=()=>old?.onmessage({owner:prior,sequence:seq,event:{type:'terminal',outcome:'unknown'}});
        receipt.version=++version;receipt.execution=undefined;outcome=undefined;
        p.external={format:1,projectId,chatArea:'main',queueId,itemId:receipt.itemId,generation:p.original??owner.generation,submissionId:receipt.submissionId,
          version,executionId:owner.executionId,action};p.externalChanges=(p.externalChanges??0)+1;
        if(p.newHold || p.nextRunning){owner={...owner,executionId:crypto.randomUUID()};receipt.execution=owner;outcome=p.newHold?'unknown':undefined;receipt.version=++version;p.newItem=crypto.randomUUID();channel=undefined;log.length=0;}
        if(p.barrier){p.failed=true;p.unconfirmed=true;receipt.execution=prior;outcome='unknown';}
      },
      todos:(revision:number,todos:unknown[],scope={})=>{
        const snapshot={format:1,projectId,queueId,contextGeneration:0,revision,todos,truncated:false,...scope};
        if (!Object.keys(scope).length && revision>(probeState().savedTodos?.revision??0)) probeState().savedTodos=snapshot;
        push({type:'nativeTodos',snapshot});
      },
      detach:()=>{channel=undefined;},
      rotate:()=>{const old=channel, prior=owner;channel=undefined;
        owner={...owner,generation:owner.generation+1,executionId:crypto.randomUUID()};
        anchorId=owner.executionId;log.length=0;waiting.clear();outcome=undefined;
        receipt={...receipt,generation:owner.generation,version:++version,execution:owner,itemId:crypto.randomUUID()};
        probeState().late=()=>old?.onmessage({owner:prior,sequence:1,event:{type:'permission',name:'旧代授权',requestId:'old',input:{}}});
      },
      reject: () => { reject = true; }, invalid: () => { invalid = true; } }, __TAURI_INTERNALS__: {
      transformCallback: () => 1, unregisterCallback: () => {},
      /** Never use a model, network service or actual desktop queue in the browser tests. */
      async invoke(command: string, args: any) {
        if (command === 'list_projects') return { projects: [{ projectId, path: '/work/site', displayName: '隔离项目', state: 'open', runtimes: state() }], setup: { finished: true } };
        if (command === 'load_preferences') return language ? {theme:'system',language,size:'normal',uiFont:'system',chatFont:'inherit'} : null;
        if (command === 'list_providers') return [{ id: providerId, protocol: 'anthropic', models: ['local/model'], defaultModel: 'local/model', enabled: true, revision, name: '本机样例' }];
        if (command === 'list_files' && args.projectId === projectId && args.path === '') return [];
        if (command === 'runtime_states') return state();
        if (command === 'restart_runtime') {
          if (args.projectId !== projectId || args.chatArea !== 'main' || args.generation !== owner.generation) throw 'STALE';
          if (probeState().failed || !outcome && receipt) throw '当前工作区还有未结束的任务，请先处理队列。';
          calls.push({ command, args });
          owner = { ...owner, generation: owner.generation + 1 };
          return state()[0];
        }
        if (command==='retry_runtime' && probeState().failed && probeState().external && !probeState().unconfirmed) {
          if(args.generation!==owner.generation || args.chatArea!=='main') throw 'STALE';
          calls.push({command,args});
          probeState().failed=false;
          owner={...owner,generation:owner.generation+1};
          return state()[0];
        }
        if (command==='retry_runtime' && probeState().unconfirmed) {
          if (args.projectId!==projectId || args.generation!==owner.generation || args.chatArea!=='main') throw 'STALE';
          calls.push({command,args});
          const p=probeState();
          if (p.retryFails) { p.retryFails=false; return state()[0]; }
          p.unconfirmed=false;p.failed=false;
          if (p.recoverHeld || p.pendingFinal) {
            if (p.pendingFinal) {p.retired={...owner,queueId,itemId:receipt.itemId,version};outcome='succeeded';}
            else {p.original=owner.generation;p.holdRebuilt=true;}
            owner={...owner,generation:owner.generation+1};receipt.execution=undefined;
            return state()[0];
          }
          if (p.reviewSync || p.checkpointSync) {
            p.recovered=true;outcome='succeeded';
            if (p.checkpointSync) { p.parked=true;p.paused=true;messages.at(-1).requestTrace.task.phase='paused'; }
          }
          if (p.checkpointSync) p.retired={...owner,queueId,itemId:receipt.itemId,version:version+1,...p.badRetired};
          owner={...owner,generation:owner.generation+1};
          if (!p.reviewSync) receipt.version=++version;
          receipt.execution=undefined;
          return state()[0];
        }
        if (command === 'image_open' && args.taskId === receipt?.imageTaskId && args.imageId === messages[0]?.imageResult.images[0].id) return { url: Reflect.get(window, 'probe').picture };
        if (command === 'tool_detail') {
          // As the native side reads it from the session file of the CLI.
          calls.push({ command, args });
          const cfg = probeState(), asked = log.concat(cfg.oldLog ?? []).map(p => p.event).filter(e => e.id === args.call);
          if (cfg.detailFault) { cfg.detailFault = false; throw 'IO'; }
          const use = asked.filter((e: any) => e.type === 'tool' && e.input).at(-1), result = asked.find(e => e.type === 'toolResult');
          return use ? { name: use.name, input: use.input, content: cfg.detailLate-- > 0 ? null : result?.content ?? null, failed: !!result?.failed } : null;
        }
        if (command === 'load_area') {
          const probe=Reflect.get(window,'probe');probe.loads=(probe.loads??0)+1;
          if(probe.loss && probe.late && !outcome)probe.observed=true;
          if (probe.loss && probe.late && probe.delayRead && args.chatArea==='main') {
            probe.delayRead=false;
            const frozen={...args,state:'open',draft:{text:'',attachments:[]},messages:structuredClone(messages),queue:{queueId,version:receipt.version,paused:null,items:[]}};
            await new Promise<void>(resolve=>{probe.releaseRead=resolve;});return frozen;
          }
          if (receipt && outcome && args.chatArea==='main' && probe.afterTerminal) {
            const cfg=probe.afterTerminal;
            cfg.reads=(cfg.reads??0)+1;
            if (cfg.reads <= cfg.failures) throw 'IO';
            const frozen={...args,state:'open',draft:{text:'',attachments:[]},messages:structuredClone(messages),
              queue:{queueId,version:receipt.version,paused:null,items:[]}};
            if (cfg.stale) {cfg.stale=false; frozen.queue.version--;}
            if (cfg.missing) frozen.messages=[];
            else if (!structure() && frozen.messages.length) frozen.messages.at(-1).committedItem=receipt.itemId;
            if (cfg.hold) {cfg.hold=false;await new Promise<void>(resolve=>{probe.releaseRead=resolve;});}
            return frozen;
          }
          if (receipt && args.chatArea==='main' && (probe.pendingFinal || (probe.recoverHeld && !probe.holdRebuilt))) {
            return {...args,state:'open',queuePending:!!probe.unconfirmed,messages:structuredClone(messages),draft:{text:'',attachments:[]},
              queue:{queueId,version:receipt.version-Number(!!probe.unconfirmed),paused:null,items:probe.unconfirmed?[{itemId:receipt.itemId,executionId:owner.executionId,revision:1,sequence:1,state:'running',text:'队首',attachments:[]}]:[]},
              selection:{normal:null,taskFlow:null,compaction:null},policy:{reasoningEffort:'auto',autoCompact:false,permissionMode:'acceptEdits'}};
          }
          if (receipt && probe.external && args.chatArea==='main') {
            probe.externalRead=(probe.externalRead??0)+1;
            if (probe.readFault) {probe.readFault=false;probe.readErrors=1;throw 'IO';}
            const reviewDecision=probe.noDecision || probe.unconfirmed ? undefined : {...probe.external,...probe.badDecision};
            const items=probe.newHold || probe.nextRunning?[{itemId:probe.newItem,executionId:owner.executionId,revision:2,sequence:2,state:probe.newHold?'unknown':'running',text:'新任务',attachments:[]}]:
              probe.barrier?[{itemId:probe.nextItem??=crypto.randomUUID(),revision:1,sequence:2,state:'waiting',text:'后继',attachments:[]}]:[];
            const reviewDecisions=probe.decisions && structuredClone(probe.decisions);
            if (probe.invalidList==='reverse') reviewDecisions.reverse();
            if (probe.invalidList==='duplicate') reviewDecisions[1]=reviewDecisions[0];
            if (probe.invalidList==='missing') reviewDecisions.shift();
            return {...args,state:'open',messages:structuredClone(messages),draft:{text:'',attachments:[]},reviewDecision,reviewDecisions,
              queue:{queueId,version:receipt.version,paused:probe.resumed ? null : probe.newHold?'unknown':probe.external.action==='stop'||(probe.barrier&&!probe.unconfirmed)?'manual':null,items,
                ...(probe.skippedBatch ? {batch:{format:1,atVersion:receipt.version,id:receipt.itemId,phase:'ended',completed:0,total:1,
                  rows:[{itemId:receipt.itemId,number:1,title:'测试任务',state:'skipped',terminalExecutionId:probe.external.executionId,attachmentCount:0,canReadDetail:true}]}} : {})},
              selection:{normal:null,taskFlow:null,compaction:null},policy:{reasoningEffort:'auto',autoCompact:false,permissionMode:'acceptEdits'}};
          }
          if (receipt && probe.parked && args.chatArea==='main') {
            const head={itemId:receipt.itemId,revision:2,sequence:1,state:'waiting',text:'已保存',attachments:[],displayAnchor:anchorId,
              displayTurn:1,taskFlow:true,flowDone:0,flowStatus:{reason:'retry',stepId:'only',requiresReview:false,retriesUsed:1,...(!probe.paused && !probe.checkpointSync?{remainingMs:4000}:{})},
              plan:{title:'核对',summary:'等待',tasks:[{title:'下一步',id:'only',status:'pending'}]}};
            return {...args,state:'open',messages:structuredClone(messages),draft:{text:'',attachments:[]},queue:{queueId,version:receipt.version,paused:probe.paused?'manual':null,items:[head]},
              selection:{normal:null,taskFlow:null,compaction:null},policy:{reasoningEffort:'auto',autoCompact:false,permissionMode:'acceptEdits'}};
          }
          if (receipt && probe.successorId && args.chatArea==='main' && !(probe.third && !outcome && !probe.thirdId) && (!probe.unconfirmed || probe.reviewSync)) {
            if (probe.readFault) {probe.readFault=false;probe.readErrors=(probe.readErrors??0)+1; throw 'IO';}
            const reviewed=probe.reviewed;
            const stepId=probe.legacyKeep || probe.firstGap ? null : 'only';
            const reviewDecision=reviewed && !probe.unconfirmed && (!probe.third || probe.tailGap) && !probe.cleared && !probe.noDecision ? {format:1,action:'retryStep',projectId,chatArea:'main',queueId,version:probe.decisionVersion,
              generation:probe.decisionGeneration??owner.generation,executionId:owner.executionId,itemId:receipt.itemId,anchorId,turn:displayTurn,stepId,flowDone:0,...probe.badDecision}:undefined;
            const head={itemId:receipt.itemId,executionId:reviewed?undefined:owner.executionId,revision:reviewed?4:3,
              claimGeneration:reviewed?undefined:probe.original??owner.generation,
              sequence:1,state:reviewed?'waiting':'unknown',text:'工作流核对'.repeat(24),attachments:[],displayAnchor:anchorId,
              displayTurn,taskFlow:!probe.legacyKeep,flowDone:0,flowStatus:probe.legacyKeep?undefined:{reason:reviewed?'hold':'review',stepId,requiresReview:!reviewed,retriesUsed:1},
              plan:probe.firstGap?undefined:{title:'工作流',summary:'核对',tasks:[{title:'下一步',id:'only',description:'保留步骤',status:'pending'}]}};
            const tail=probe.tailId?[{itemId:probe.tailId,revision:1,sequence:2,state:'waiting',text:'后继',attachments:[]}]:[];
            const reviewDecisions=reviewDecision && probe.historyProofs ? [...probe.historyProofs, {...reviewDecision,submissionId:receipt.submissionId}] : undefined;
            return {...args,state:'open',messages:structuredClone(messages),draft:{text:'',attachments:[]},nativeTodos:probe.savedTodos,reviewDecision,reviewDecisions,
              queue:{queueId,version:receipt.version,paused:probe.cleared?null:reviewed?'manual':'unknown',items:probe.cleared?[]:[head,...tail]},
              selection:{normal:null,taskFlow:null,compaction:null},policy:{reasoningEffort:'auto',autoCompact:false,permissionMode:'acceptEdits'}};
          }
          if (receipt && outcome && probe.lostTicket && args.chatArea==='main') {
            const items=probe.cleared ? [] : [{itemId:receipt.itemId,revision:3,sequence:1,state:'waiting',text:'等待步骤',attachments:[],
              displayAnchor:anchorId,displayTurn:1,taskFlow:true,flowDone:0,failureReason:'autoContinue',
              flowStatus:{reason:'retry',stepId:'only',requiresReview:false,retriesUsed:1},
              plan:{title:'工作流',summary:'核对续推',tasks:[{title:'下一步',id:'only',description:'仅核对',status:'pending'}]}}];
            return {...args,state:'open',messages:structuredClone(messages),imageContext:0,nativeTodos:structuredClone(probe.savedTodos),
              draft:{text:'',attachments:[]},queue:{queueId,version:receipt.version,paused:probe.cleared?null:'manual',items},
              selection:{normal:null,taskFlow:null,compaction:null},policy:{reasoningEffort:'auto',autoCompact:false,permissionMode:'acceptEdits'}};
          }
          if (receipt && probe.stress && !outcome) {
            const items=Array.from({length:55},(_,n)=>({itemId:n===0?receipt.itemId:`tail-${n}`,state:n===0?'running':'waiting',
              revision:1,sequence:n+1,text:`工作项 ${n+1}`,attachments:[],...(n===0?{displayAnchor:anchorId,displayTurn,executionId:owner.executionId}:{})}));
            const rows=items.map(i=>({itemId:i.itemId,title:i.text,state:i.state,number:i.sequence,canReadDetail:false,attachmentCount:0}));
            return {...args,state:'open',messages:[],draft:{text:'',attachments:[]},queue:{queueId,version:receipt.version,paused:null,items,
              batch:{format:1,atVersion:receipt.version,id:receipt.itemId,currentItemId:receipt.itemId,phase:'active',completed:0,total:55,rows}},
              selection:{normal:null,taskFlow:null,compaction:null},policy:{reasoningEffort:'auto',autoCompact:false,permissionMode:'acceptEdits'}};
          }
        }
        if (command === 'load_area') return { ...args, state: 'open', imageContext:0,nativeTodos:args.chatArea==='main'?structuredClone(probeState().savedTodos):undefined, messages: args.chatArea === 'main' ? structuredClone(messages) : [], draft: { text: '', attachments: [] },
          queue: { queueId, version: receipt?.version ?? 1, paused: outcome === 'unknown' ? 'unknown' : null, items: receipt && args.chatArea === 'main' && (!outcome || outcome === 'unknown') ? [{ itemId: receipt.itemId, submittedAtMs:probeState().submittedAtMs, ...(structure()?{displayAnchor:anchorId,displayTurn}:{}),
            ...(probeState().gap && (displayTurn>1 || probeState().firstGap) ? {taskFlow:!probeState().legacyKeep,flowDone:0,flowStatus:probeState().legacyKeep?undefined:{stepId:probeState().firstGap?null:'only',reason:'ready',requiresReview:false,retriesUsed:1}} : {}),
            imageTaskId: receipt.imageTaskId, executionId: owner.executionId, revision: 1, sequence: 1, text: receipt.imageTaskId ? 'image summary' : '测试任务', state: outcome === 'unknown' ? 'unknown' : 'running', attachments: [], ...(probeState().maintenance ? {autoCompacting:displayTurn===1,text:displayTurn===1?'未发送 A':'编辑后 B',attachments:[{name:displayTurn===1?'old.png':'new.png',resourceId:'f'}]}:{}) }] : [] },
          selection: { normal: null, taskFlow: null, compaction: null }, policy: { reasoningEffort: 'auto', autoCompact: false, permissionMode: 'acceptEdits' } };
        calls.push({ command, args: { ...args, events: undefined, attached:undefined } });
        if (command === 'submit_execution') {
          const input = args.input;
          if (outcome==='cancelled' || (probeState().loss && outcome && outcome!=='unknown')) {
            owner={...owner,executionId:crypto.randomUUID()}; anchorId=owner.executionId; displayTurn=1; receipt=undefined; outcome=undefined; channel=undefined; log.length=0;
          }
          if (input.providerId !== providerId || input.queueId !== queueId || input.revision !== revision || input.generation !== owner.generation || receipt) throw 'wrong submission';
          if (delay) await new Promise<void>(r => { resolve = r; });
          receipt = { projectId, chatArea: 'main', generation: owner.generation, queueId, submissionId: input.submissionId, draftRevision: input.draftRevision, version: ++version, itemId: crypto.randomUUID(), execution: invalid ? { ...owner, generation: 1 } : owner };
          return receipt;
        }
        if (command === 'change_queue' && probeState().skippedBatch) {
          const p = probeState(), change = args.change;
          if (args.target.queueId !== queueId || args.target.generation !== owner.generation || change.version !== receipt.version) throw 'STALE';
          if (change.action === 'review' && change.keepPaused && change.executionId === owner.executionId && outcome === 'unknown') {
            p.elsewhere('stop'); return;
          }
          if (change.action === 'resume' && !p.failed && p.external && !p.resumed) {
            p.resumed = true; receipt.version = ++version; return;
          }
          throw 'BAD_PRECONDITION';
        }
        if(command==='change_queue' && probeState().racing && ['review','retryStep','forceContinue'].includes(args.change.action)) {
          const p=probeState();
          if(args.change.version!==receipt.version || args.change.executionId!==owner.executionId ||
             (p.racing==='stop' ? args.change.action!=='retryStep' : args.change.action!=='forceContinue' && !args.change.keepPaused)) throw 'BAD_PRECONDITION';
          if(p.racing==='twice'||p.racing==='wrongVersion') {
            p.laterReview();
            if(p.racing==='wrongVersion')p.decisions[0].version++;
          } else if(p.racing==='keep') p.keepElsewhere();
          else p.elsewhere(p.racing);
          throw 'STALE_REVISION';
        }
        if (command==='change_queue' && probeState().firstGap && args.change.action==='resumeFlow') {
          const p=probeState();
          if (!p.reviewed || displayTurn!==1 || args.change.version!==receipt.version || args.change.itemId!==receipt.itemId || args.change.stepId!==null) throw 'STALE';
          p.historyProofs=[{format:1,action:'retryStep',projectId,chatArea:'main',queueId,version:p.decisionVersion,generation:owner.generation,
            executionId:owner.executionId,itemId:receipt.itemId,submissionId:receipt.submissionId,anchorId,turn:displayTurn,stepId:null,flowDone:0}];
          p.reviewed=false;p.successorId=undefined;displayTurn++;channel=undefined;outcome=undefined;log.length=0;
          owner={...owner,executionId:crypto.randomUUID()};receipt={...receipt,execution:owner,version:++version};
          return;
        }
        if (command==='change_queue' && probeState().middle && args.change.action==='resumeFlow') {
          const p=probeState();
          if (!p.reviewed || p.third || args.change.version!==receipt.version || args.change.itemId!==receipt.itemId || args.change.stepId!=='only') throw 'STALE';
          if (p.saveHeld && p.tailGap) {
            p.historyProofs=[{format:1,action:'retryStep',projectId,chatArea:'main',queueId,version:p.decisionVersion,generation:owner.generation,
              executionId:owner.executionId,itemId:receipt.itemId,submissionId:receipt.submissionId,anchorId,turn:displayTurn,stepId:'only',flowDone:0}];
            p.saveHeld=false;
          }
          p.third=true;displayTurn=3;channel=undefined;outcome=undefined;log.length=0;
          if (p.tailGap) p.reviewed=false;
          owner={...owner,executionId:crypto.randomUUID()};
          receipt={...receipt,execution:owner,version:++version};
          messages.at(-1).requestTrace.task.phase='betweenSteps';
          return;
        }
        if (command==='change_queue' && probeState().gap && args.change.action==='clearFlow') {
          const p=probeState();
          if (!p.reviewed||args.change.version!==receipt.version||args.change.itemId!==receipt.itemId||args.change.revision!==4||p.cleared) throw 'STALE';
          p.cleared=true;receipt.version=++version;
          const visible=messages.at(-1);
          if (!p.third) visible.clearTail=[p.successorId];
          else if (p.tailGap) visible.clearTail=[p.successorId,p.thirdId];
          else visible.clearGaps={format:1,start:1,entries:[{ordinal:2,executionId:p.successorId}]};
          Object.assign(visible.requestTrace.task,{phase:'cleared',viewRevision:p.third?4000000:3000000});
          return;
        }
        if (command==='change_queue' && probeState().successorId && args.change.action==='retryStep') {
          if (args.change.version!==receipt.version || args.change.executionId!==owner.executionId || probeState().reviewed) throw 'STALE';
          if(probeState().preCommitError) throw 'IO';
          probeState().reviewed=true;receipt.version=++version;probeState().decisionVersion=version;
          outcome=undefined;receipt.execution=undefined;
          if (messages.at(-1)?.requestTrace) {
            delete messages.at(-1).reviewSuccessor;
            messages.at(-1).requestTrace.task.phase='paused';
          }
          if (probeState().reviewSync) {
            Object.assign(probeState(),{failed:true,unconfirmed:true,decisionGeneration:owner.generation});
            outcome='unknown';receipt.execution=owner;
            throw 'IO';
          }
          if(probeState().postCommitError) throw 'IO';
          return;
        }
        if (command==='change_queue' && probeState().lostTicket && args.change.action==='clearFlow') {
          if (args.change.version!==receipt.version || args.change.revision!==3 || args.change.itemId!==receipt.itemId || probeState().cleared) throw 'STALE';
          probeState().cleared=true;receipt.version=++version;
          const task=messages.at(-1).requestTrace.task;task.phase='cleared';task.viewRevision++;
          return;
        }
        if (command === 'watch_execution') {
          const probe=Reflect.get(window,'probe');
          if (probe.loss && probe.misses-- > 0) {
            const old=args.events,prior=owner;
            if(probe.partial && !log.length) { channel=old; push({type:'text',segment:0,delta:'前缀'}); channel=undefined; }
            probe.late=()=>old.onmessage({owner:prior,sequence:log.length+1,event:{type:'text',segment:0,delta:'旧通道'}});
            throw 'STALE_EXECUTION';
          }
          const fast = Reflect.get(window, 'probe').fast;
          if (fast) {
            if (fast === 'saved') {
              push({type:'request',modelRequestId:'only',request:{executionId:owner.executionId,modelRequestId:'only',ordinal:0,origin:'main',state:'completed',usageRevision:0}});
              push({type:'text',modelRequestId:'only',segment:0,delta:'订阅前已保存'});
              push({type:'finalParts',segments:[0]});
              push({type:'taskState',phase:'succeeded'});
              push({type:'terminal',outcome:'succeeded'});
            } else outcome = 'succeeded'; // idle and no queue head, but no durable answer either
            throw 'STALE_EXECUTION';
          }
          args.attached?.onmessage(owner);
          channel = args.events;
          for (const packet of log) {
            const e=packet.event;
            if ((e.type==='permission'||e.type==='question') && !waiting.has(e.requestId)) channel.onmessage({...packet,event:{type:'closed',requestId:e.requestId,resolution:'expired'}});
            else channel.onmessage(packet);
          }
          return;
        }
        if (command === 'answer_execution') {
          if (reject) { reject = false; throw 'STALE_EXECUTION'; }
          if (delay) await new Promise<void>(r => { resolve = r; });
          const decision = args.decision;
          const resolution = decision.action === 'allow' ? 'allowed' : decision.action === 'deny' ? 'denied' : decision.action === 'cancel' ? 'cancelled'
            : decision.replies.length > 1 ? 'mixed' : decision.replies[0].custom ? 'custom' : decision.replies[0].choices.length > 1 ? 'multiple' : 'single';
          push({ type: 'closed', requestId: args.requestId, resolution });
          return { execution: owner, requestId: args.requestId, resolution };
        }
        if (command === 'stop_execution') return 'cancelled';
        throw new Error(command);
      },
    } });
  },language);
  await page.emulateMedia({ colorScheme: 'dark' });
  await page.setViewportSize({ width: 1120, height: 740 });
  await page.goto('/');
  await page.locator('[data-area=main]').click();
  const chat = page.frameLocator('iframe');
  const input = chat.locator('[data-role=composer]'), send = chat.locator('[data-role=send]');
  const stop = chat.locator('[data-queue-action=stop]');
  // The iframe exposes the static button before the area bridge has enabled native submission.
  await expect(chat.locator('[data-cli-input]')).toBeVisible();
  await expect(send).toBeVisible();
  /** Pass synthetic upstream events through the active native subscription only. */
  async function push(event: object, foreign = false) {
    await page.evaluate(([event, foreign]) => Reflect.get(window, 'probe').push(event, foreign), [event, foreign]);
  }
  const action = (name: string) => page.evaluate(key => Reflect.get(window, 'probe')[key](), name);
  const calls = () => page.evaluate(() => Reflect.get(window, 'probe').calls as { command: string; args: any }[]);
  /** Exercise normal composer submission instead of calling the renderer's message handler. */
  async function submit() {
    await input.fill('测试任务'); await send.click();
    await expect.poll(async () => (await calls()).filter(c => c.command === 'watch_execution').length).toBe(1);
    await expect(stop).toBeVisible();
  }
  return { errors, chat, input, send, stop, submit, calls, push, action };
}
