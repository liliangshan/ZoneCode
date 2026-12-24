import { test, expect } from '@playwright/test';
import { desktopQueue } from './desktopQueue';

// An unchanged conversation key is important: a remount would mask the original input lock.
for (const saved of [true,false]) for(const mode of ['waiting','handshake','unknown','ordinaryReview','pendingStay','pendingRemount','receipt','mismatch','clear','remount','resume','resumeFlow'] as const) {
  test(`Z26 ${mode} original mount ${saved?'saved':'scratch'}`,async({page},info)=>{
    const {input,action,chat,queue,errors}=await desktopQueue(page,saved?'draft':true);
    const original=await page.locator('iframe').elementHandle();
    await page.evaluate(mode=>{
      const api=Reflect.get(window,'__TAURI_INTERNALS__'), invoke=api.invoke.bind(api);
      const stats={submits:0,retries:0,changes:0,lookups:0,watches:0,valid:mode!=='mismatch',ready:mode!=='handshake'};
      Reflect.set(window,'reconcile',stats);
      const resume=mode==='resume'||mode==='resumeFlow';
      const firstClaim=mode==='pendingRemount'||mode==='pendingStay';
      const review=mode==='unknown'||mode==='ordinaryReview'||firstClaim;
      let request:any,receipt:any,row:any,decision:any;
      function state(){
        const failed=mode!=='receipt' && !stats.retries;
        const running=resume && stats.changes;
        const queueVersion=(failed?1:stats.changes?4:3)+(firstClaim?1:0);
        return {projectId:request.projectId,chatArea:'main',conversationId:request.queueId,generation:request.generation+stats.retries,
          cwd:stats.ready?'/fixture':null,pid:failed?null:22,executionReady:!failed&&stats.ready,failure:failed?'preparation':null,status:failed?'failed':!stats.ready?'starting':running?'running':'idle',
          execution:running?receipt.execution:undefined,queueVersion,recoveryPending:failed};
      }
      api.invoke=async(cmd:string,args:any)=>{
        if(cmd==='submit_execution'){
          stats.submits++;request=args.input;
          const itemId=crypto.randomUUID(),executionId=crypto.randomUUID();
          const {projectId,chatArea,queueId,generation,submissionId,draftRevision}=request;
          const execution={projectId,chatArea,generation,executionId};
          receipt={projectId,chatArea,queueId,generation,submissionId,draftRevision,itemId,version:2,
            kind:mode==='unknown'?'claimed':'saved',execution:review?execution:null};
          row={itemId,state:review?'unknown':'waiting',text:request.text,revision:review?2:1,sequence:1,attachments:[],
            ...(mode==='clear'||mode==='resumeFlow'?{taskFlow:true,flowDone:0}:{}),
            ...(review?{directOnly:mode==='unknown',claimGeneration:generation,executionId}:{})};
          if(mode==='receipt'){await invoke(cmd,args);}
          throw 'DURABILITY_UNCERTAIN';
        }
        if(!request || (mode==='receipt' && cmd!=='lookup_submission'))return invoke(cmd,args);
        const current=state();
        if(cmd==='runtime_states')return [current];
        if(cmd==='retry_runtime'){
          if(args.generation!==current.generation || !current.failure)throw 'STALE';
          stats.retries++;return state();
        }
        if(cmd==='load_area' && args.chatArea==='main'){
          const v=await invoke(cmd,args);
          if(firstClaim && current.recoveryPending) return {...v,queuePending:true,queue:{queueId:request.queueId,version:current.queueVersion,paused:null,
            items:[{itemId:row.itemId,text:row.text,state:'waiting',revision:1,sequence:1,attachments:[]}]}};
          const unadmitted=mode==='unknown' && current.recoveryPending;
          return {...v,queuePending:current.recoveryPending && !unadmitted,...(decision?{reviewDecisions:[decision]}:{}),
            queue:{queueId:request.queueId,version:unadmitted?2:current.queueVersion,paused:!stats.changes&&!current.recoveryPending?(review?'unknown':'manual'):null,
            items:unadmitted?[{...row,state:'dispatching',revision:1}]:!stats.changes&&!current.recoveryPending||current.execution?[structuredClone(row)]:[]}};
        }
        if(cmd==='watch_execution'){
          stats.watches++;
          if(current.execution && args.execution?.executionId===current.execution.executionId)return;
          throw 'STALE_EXECUTION';
        }
        if(cmd==='lookup_submission'){
          stats.lookups++;
          if(args.submissionId!==receipt.submissionId || args.target.generation!==current.generation || current.failure) throw 'STALE';
          if(mode==='receipt')return invoke(cmd,args);
          if(current.execution)return {...receipt,observedVersion:current.queueVersion,disposition:'active'};
          if(!stats.valid)return {...receipt,draftRevision:receipt.draftRevision+1};
          return {...receipt,observedVersion:current.queueVersion,disposition:stats.changes?(decision?'reviewed':mode==='clear'?'cleared':'removed'):review?'unknown':'waiting'};
        }
        if(cmd==='change_queue'){
          if(args.target.generation!==current.generation || !stats.retries)throw 'STALE';
          if(resume){
            if(args.change.action!==mode || args.change.version!==3 || stats.changes ||
                (mode==='resumeFlow' && (args.change.itemId!==row.itemId || args.change.revision!==1))) throw 'STALE';
            const executionId=crypto.randomUUID();
            receipt.execution={projectId:request.projectId,chatArea:'main',generation:current.generation,executionId};
            Object.assign(row,{state:'running',executionId,claimGeneration:current.generation});
          }else if(review){
            if(args.change.action!=='review'||args.change.executionId!==row.executionId)throw 'STALE';
            const {projectId,chatArea,queueId,generation,submissionId,itemId}=receipt;
            decision={format:1,projectId,chatArea,queueId,generation,submissionId,itemId,executionId:row.executionId,version:current.queueVersion+1,action:'review'};
          } else if(args.change.action!==(mode==='clear'?'clearFlow':'remove')||args.change.itemId!==row.itemId)throw 'STALE';
          if(mode==='mismatch')stats.valid=false;
          stats.changes++;return;
        }
        return invoke(cmd,args);
      };
    },mode);
    const counters=()=>page.evaluate(()=>Reflect.get(window,'reconcile'));
    const flow=mode==='clear'||mode==='resumeFlow';
    const text=mode==='unknown'?'/cost':flow?'@llsccai-task fixture':mode==='pendingStay'?'sample-'.repeat(40):'hold';
    await input.fill(text);await input.press('Enter');
    const cli=chat.locator('[data-cli-input]'),send=chat.locator('[data-role=send]');
    if(mode==='receipt'){
      await expect(input).toHaveValue('');await expect(cli).toHaveCount(1);
      expect((await counters()).lookups).toBe(1);
    }else{
      const retry=page.locator('.area-row .retry');await expect(retry).toBeVisible();
      if(mode==='unknown') {
        await expect(queue.locator('[data-state=unread]')).toHaveCount(1);
        await expect(queue.locator('[data-state=running]')).toHaveCount(0);
        if(saved)await page.screenshot({path:info.outputPath('uncertain.png')});
      }
      if(mode==='ordinaryReview') {
        await expect(queue.locator('[data-state=dispatching],[data-state=running]')).toHaveCount(0);
        await expect(cli).toHaveCount(0);
      }
      const firstClaim=mode==='pendingRemount'||mode==='pendingStay';
      if(firstClaim) {
        for (const returning of mode==='pendingRemount'?[false,true]:[false]) {
          if(returning){
            await page.locator('[data-area=parallel]').click();await expect(input).toHaveValue('');
            await page.locator('[data-area=main]').click();await expect(input).toHaveValue(text);
          }
          await expect(queue.locator('li')).toHaveCount(1);
          await expect(queue.locator('[data-state=dispatching],[data-state=running]')).toHaveCount(0);
          await expect(action('remove')).toHaveCount(0);await expect(action('pause')).toHaveCount(0);
          await expect(cli).toHaveCount(0);await expect(send).toBeDisabled();
          if(mode==='pendingStay'){
            await page.setViewportSize({width:320,height:880});
            await expect.poll(()=>chat.locator('[data-chat-view]').evaluate(el=>el.clientWidth)).toBe(320);
            await queue.locator('li').hover();
            expect(await chat.locator('html,[data-chat-view],.task-queue,.task-queue li').evaluateAll(els=>Math.max(...els.map(e=>e.scrollWidth-e.clientWidth)))).toBeLessThanOrEqual(1);
            await page.setViewportSize({width:1120,height:780});
          }
          expect(await counters()).toMatchObject({submits:1,retries:0,changes:0,lookups:0,watches:0});
        }
      }
      await retry.hover();await retry.click();
      await expect(queue.locator('li')).toHaveCount(1);
      if(mode==='handshake'){
        // Native retry returns Starting first. The handshake enables execution
        // without changing generation, queue version, or conversation identity.
        expect(await counters()).toMatchObject({lookups:0,watches:0,changes:0});
        await expect(action('remove')).toHaveCount(0);
        await page.evaluate(()=>{Reflect.get(window,'reconcile').ready=true;});
        await expect(action('remove')).toBeVisible();
      }
      if(mode==='remount'){
        await page.locator('[data-area=parallel]').click();await expect(input).toHaveValue('');
        await page.locator('[data-area=main]').click();await expect(input).toHaveValue(text);
        await expect(cli).toHaveCount(0);await expect(send).toBeDisabled();
      }
      if(mode==='mismatch'){
        await expect(action('reconnect')).toBeVisible();
        await expect(action('remove')).toHaveCount(0);await expect(action('pause')).toHaveCount(0);
        await expect(cli).toHaveCount(0);await expect(send).toBeDisabled();
        await page.evaluate(()=>{Reflect.get(window,'reconcile').valid=true;});
        await action('reconnect').click();
      }
      const decision=action(mode==='unknown'||mode==='ordinaryReview'||firstClaim||flow||mode==='resume'?'pause':'remove');
      await decision.hover();
      expect(await counters()).toMatchObject({submits:1,changes:0,watches:0});
      await decision.click();
      if(flow){
        await expect(chat.locator('[data-role=task-restore-continue]')).toBeEnabled();
        await chat.locator(`[data-role=task-restore-${mode==='clear'?'clear':'continue'}]`).click();
      }
      if(mode==='resume'||mode==='resumeFlow') {
        await expect(queue.locator('li[data-state=running]')).toHaveCount(1);
        await expect(cli).toHaveCount(1);await expect(input).toHaveValue('');
        await expect.poll(counters).toMatchObject({submits:1,retries:1,changes:1,watches:1});
        expect(await original?.evaluate(node=>node.isConnected)).toBe(true);
        expect(errors).toEqual([]);return;
      }
      await expect(queue.locator('li')).toHaveCount(0);
      if(mode==='mismatch'){
        await expect(cli).toHaveCount(0);await expect(send).toBeDisabled();
        await expect(action('reconnect')).toBeVisible({timeout:10000});
        await page.evaluate(()=>{Reflect.get(window,'reconcile').valid=true;});
        await action('reconnect').click();
      }
      await expect(cli).toHaveCount(1);await expect(input).toBeEditable();
      await expect(input).toHaveValue(text);await expect(send).toBeEnabled();
      if(saved&&mode==='unknown')await page.screenshot({path:info.outputPath('resolved.png')});
      expect(await counters()).toMatchObject({submits:1,retries:1,changes:1,watches:0});
      expect(await original?.evaluate(node=>node.isConnected)).toBe(mode!=='remount' && mode!=='pendingRemount');
      await page.locator('[data-area=parallel]').click();await expect(input).toHaveValue('');
      await page.locator('[data-area=main]').click();await expect(input).toHaveValue(text);
    }
    if(mode==='receipt')expect(await original?.evaluate(node=>node.isConnected)).toBe(true);
    expect((await counters()).submits).toBe(1);expect(errors).toEqual([]);
  });
}

for (const fault of ['foreign','stale','failed'] as const) {
  test(`Z26 ${fault} snapshot while resolving an admitted submission can be reread in place`, async ({page})=>{
    const {input,chat,action,calls,errors}=await desktopQueue(page,true);
    const frame=await page.locator('iframe').elementHandle();
    const toast=chat.locator('[data-role=chat-toast]');
    await toast.evaluate(el=>{
      el.setAttribute('data-alerts','0');
      new MutationObserver(changes=>{
        const adds=changes.filter(c=>c.addedNodes.length>0).length;
        el.setAttribute('data-alerts',String(Number(el.getAttribute('data-alerts'))+adds));
      }).observe(el,{childList:true});
    });
    await page.evaluate(fault=>{
      const api=Reflect.get(window,'__TAURI_INTERNALS__'),invoke=api.invoke.bind(api);
      const probe={reads:0,fault:false};
      Reflect.set(window,'snapshotProbe',probe);
      api.invoke=async(cmd:string,args:any)=>{
        const result=await invoke(cmd,args);
        if(cmd==='submit_execution'){probe.fault=true;throw 'DURABILITY_UNCERTAIN';}
        if(probe.fault && cmd==='load_area' && args.chatArea==='main'){
          probe.reads++;
          if(fault==='failed')throw 'READ_FAILED';
          if(fault==='foreign')result.queue.queueId=crypto.randomUUID();
          else result.queue.version=0;
        }
        return result;
      };
    },fault);
    await input.fill('original');await input.press('Enter');
    await expect(action('reconnect')).toBeVisible({timeout:7500});
    await expect(chat.locator('[data-role=send]')).toBeDisabled();
    await expect(input).toHaveValue('original');await expect(toast).toHaveAttribute('data-alerts','1');
    expect((await calls()).map(c=>c.command)).toEqual(['submit_execution']);
    const reads=await page.evaluate(()=>{const p=Reflect.get(window,'snapshotProbe');p.fault=false;return p.reads;});
    expect(reads).toBeGreaterThan(0);expect(reads).toBeLessThanOrEqual(5);
    await input.fill('changed');await action('reconnect').click();
    await expect(chat.locator('[data-cli-input]')).toHaveCount(1);await expect(input).toHaveValue('changed');
    await expect.poll(async()=>(await calls()).map(c=>c.command)).toEqual(['submit_execution','lookup_submission','watch_execution']);
    await expect(toast).toHaveAttribute('data-alerts','1');
    expect(await frame?.evaluate(el=>el.isConnected)).toBe(true);expect(errors).toEqual([]);
  });
}

// The result ledger and the head pointer are private to the native reader.
// A rejected lookup is not a negative lookup, even with a plausible live row.
for (const command of [false, true]) test(`Z26 R-M5 ambiguous receipt keeps the original draft, command=${command}`, async ({page})=>{
  const {input,chat,action,calls,errors}=await desktopQueue(page,'draft');
  await page.evaluate(()=>{
    const api=Reflect.get(window,'__TAURI_INTERNALS__'),invoke=api.invoke.bind(api);
    const probe={mode:'conflict'};
    Reflect.set(window,'receiptProbe',probe);
    api.invoke=async(cmd:string,args:any)=>{
      const result=await invoke(cmd,args);
      if(cmd==='submit_execution')throw 'DURABILITY_UNCERTAIN';
      if(cmd==='load_area' && args.chatArea==='main' && result.queue.items.length){
        const rows=result.queue.items;
        if(probe.mode==='swapped')rows.unshift({itemId:crypto.randomUUID(),revision:1,text:'earlier',state:'waiting',attachments:[]});
        if(probe.mode==='duplicate')rows.push(structuredClone(rows[0]));
      }
      if(cmd==='lookup_submission'){
        if(probe.mode==='conflict')throw 'STALE';
        return {...result,observedVersion:result.version,disposition:'active'};
      }
      return result;
    };
  });
  const text=command?'/cost':'original';
  const chips=chat.locator('[data-role=attachments] .attachment-pill');
  if(!command){
    await input.evaluate(el=>{
      const dt=new DataTransfer();dt.items.add(new File(['fixture'],'draft.txt',{type:'text/plain'}));
      const e=new Event('drop',{bubbles:true,cancelable:true});Object.defineProperty(e,'dataTransfer',{value:dt});el.dispatchEvent(e);
    });
    await expect(chips).toHaveCount(1);
  }
  await input.fill(text);await input.press('Enter');
  const counts=async()=>{
    const ops=await calls();
    return ['submit_execution','lookup_submission','change_queue'].map(cmd=>ops.filter(c=>c.command===cmd).length);
  };
  let lookups=1;
  for(const mode of ['swapped','duplicate','valid']){
    await expect.poll(counts).toEqual([1,lookups,0]);
    await expect(action('reconnect')).toBeVisible();
    await expect(input).toHaveValue(text);await expect(chips).toHaveCount(command?0:1);
    await expect(chat.locator('[data-role=send]')).toBeDisabled();
    await input.press('Enter');
    await page.evaluate(mode=>{Reflect.get(window,'receiptProbe').mode=mode;},mode);
    await action('reconnect').click();lookups++;
  }
  await expect(input).toHaveValue('');await expect(chips).toHaveCount(0);
  await expect.poll(counts).toEqual([1,lookups,0]);
  expect(errors).toEqual([]);
});

for(const late of [false,true])test(`Z26 delayed lookup cannot clear new text or the original attachment, late=${late}`,async({page})=>{
  const {input,chat,errors,calls}=await desktopQueue(page,true);
  const toast=chat.locator('[data-role=chat-toast]');
  await toast.evaluate(el=>{
    el.setAttribute('data-alerts','0');
    new MutationObserver(changes=>{
      const adds=changes.filter(c=>c.addedNodes.length>0).length;
      el.setAttribute('data-alerts',String(Number(el.getAttribute('data-alerts'))+adds));
    }).observe(el,{childList:true});
  });
  await page.evaluate(late=>{
    const api=Reflect.get(window,'__TAURI_INTERNALS__'),invoke=api.invoke.bind(api);
    api.invoke=async(cmd:string,args:any)=>{
      const result=await invoke(cmd,args);
      if(cmd==='submit_execution'){
        if(!late)throw 'DURABILITY_UNCERTAIN';
        await new Promise<void>(done=>Reflect.set(window,'releaseOld',done));
      }
      if(cmd==='lookup_submission')await new Promise<void>(done=>Reflect.set(window,'releaseQuery',done));
      return result;
    };
  },late);
  await input.evaluate(el=>{
    const dt=new DataTransfer();dt.items.add(new File(['fixture'],'draft.txt',{type:'text/plain'}));
    const event=new Event('drop',{bubbles:true,cancelable:true});Object.defineProperty(event,'dataTransfer',{value:dt});el.dispatchEvent(event);
  });
  const chips=chat.locator('[data-role=attachments] .attachment-pill');
  await expect(chips).toHaveCount(1);await input.fill('original');await input.press('Enter');
  await expect.poll(()=>page.evaluate(()=>typeof Reflect.get(window,'releaseQuery')),{timeout:12000}).toBe('function');
  if(late)await page.evaluate(()=>Reflect.get(window,'releaseOld')());
  await input.fill('edited');await input.press('Enter');
  await expect(chat.locator('[data-role=send]')).toBeDisabled();
  await page.evaluate(()=>Reflect.get(window,'releaseQuery')());
  await expect(chat.locator('[data-cli-input]')).toHaveCount(1);
  await expect(input).toHaveValue('edited');await expect(chips).toHaveCount(1);
  // The background update check runs on its own timer and can fall into a slow run.
  await expect.poll(async()=>(await calls()).map(c=>c.command).filter(c=>c!=='check_environment_updates')).toEqual(['submit_execution','lookup_submission','watch_execution']);
  await expect(toast).toHaveAttribute('data-alerts','1');
  expect(errors).toEqual([]);
});

test('Z26 reviewed original and late acknowledgement cannot release a new generation hold',async({page})=>{
  const {input,chat,queue,action,errors}=await desktopQueue(page,'draft');
  await page.evaluate(()=>{
    const api=Reflect.get(window,'__TAURI_INTERNALS__'), invoke=api.invoke.bind(api);
    const probe={submits:0,reads:0,stale:0,watches:0,reviews:0,returned:false};
    Reflect.set(window,'cross',probe);
    let old:any, fresh:any,decision:any;
    api.invoke=async(cmd:string,args:any)=>{
      if(cmd==='submit_execution'){
        probe.submits++;
        const {projectId,chatArea,generation,queueId,submissionId,draftRevision}=args.input;
        const executionId=crypto.randomUUID(),itemId=crypto.randomUUID();
        const owner={projectId,chatArea,generation,executionId};
        decision={...owner,itemId,queueId,submissionId,version:5,format:1,action:'review'};
        old={projectId,chatArea,generation,queueId,submissionId,draftRevision,version:2,itemId,kind:'saved',execution:owner};
        await new Promise<void>(resolve=>Reflect.set(window,'lateReply',resolve));
        probe.returned=true;
        return old;
      }
      if(cmd==='watch_execution') {probe.watches++;throw 'STALE';}
      if(cmd==='change_queue' && args.change.action!=='detach'){
        probe.reviews++;
        if(args.change.action!=='review'||args.change.executionId!==fresh.executionId||args.change.version!==8||args.target.generation!==fresh.claimGeneration)throw 'STALE';
        return;
      }
      if(old && !fresh && cmd==='load_area' && args.chatArea==='parallel'){
        fresh={itemId:crypto.randomUUID(),executionId:crypto.randomUUID(),claimGeneration:old.generation+1,revision:2,
          sequence:2,attachments:[],text:'next',state:'unknown'};
      }
      if(fresh){
        const version=probe.reviews?9:8;
        if(cmd==='runtime_states')return [{projectId:old.projectId,chatArea:'main',generation:fresh.claimGeneration,
          conversationId:old.queueId,status:'idle',executionReady:true,queueVersion:version,failure:null,pid:41,cwd:'/fixture'}];
        if(cmd==='load_area' && args.chatArea==='main')return {...await invoke(cmd,args),reviewDecisions:[decision],
          queue:{queueId:old.queueId,version,items:probe.reviews?[]:[fresh],paused:probe.reviews?null:'unknown'}};
        if(cmd==='lookup_submission'){
          probe.reads++;
          if(args.submissionId!==old.submissionId || args.target.generation!==fresh.claimGeneration){probe.stale++;throw 'STALE';}
          return {...old,observedVersion:version,disposition:'reviewed'};
        }
      }
      return invoke(cmd,args);
    };
  });
  const counts=()=>page.evaluate(()=>Reflect.get(window,'cross'));
  await input.fill('prior');await input.press('Enter');
  await expect.poll(async()=>(await counts()).submits).toBe(1);
  await input.fill('later');
  await page.locator('[data-area=parallel]').click();await expect(input).toHaveValue('');
  await page.locator('[data-area=main]').click();await expect(input).toHaveValue('later');
  await expect(action('pause')).toBeVisible();await expect(queue.locator('li')).toHaveCount(1);
  await expect(chat.locator('[data-submission-pending]')).toHaveCount(0);
  await page.evaluate(()=>Reflect.get(window,'lateReply')());
  await expect.poll(counts).toEqual({submits:1,reads:1,stale:0,watches:0,reviews:0,returned:true});
  await expect(chat.locator('[data-cli-input]')).toHaveCount(0);await expect(input).toHaveValue('later');
  await expect(chat.locator('[data-role=send]')).toBeDisabled();
  await action('pause').click();await expect(chat.locator('[data-cli-input]')).toHaveCount(1);
  await expect(input).toHaveValue('later');
  expect(await counts()).toEqual({submits:1,reads:1,stale:0,watches:0,reviews:1,returned:true});
  expect(errors).toEqual([]);
});

for(const transfer of [false,true])test(`Z26 old submit reply cannot settle a new draft, remount=${transfer}`,async({page})=>{
  const {input,chat,calls,errors}=await desktopQueue(page,'draft');
  await page.evaluate(()=>{
    const api=Reflect.get(window,'__TAURI_INTERNALS__'),invoke=api.invoke.bind(api);
    let first=true;
    api.invoke=async(cmd:string,args:any)=>{
      const r=await invoke(cmd,args);
      if(cmd==='submit_execution' && first){
        first=false;
        await new Promise<void>(resolve=>Reflect.set(window,'oldResponse',resolve));
      }
      return r;
    };
  });
  await input.fill('old');await input.press('Enter');
  await page.waitForFunction(()=>!!Reflect.get(window,'oldResponse'));
  await input.fill('new');
  if(transfer){
    await page.locator('[data-area=parallel]').click();await expect(input).toHaveValue('');
    await page.locator('[data-area=main]').click();
  }
  await expect.poll(async()=>(await calls()).filter(c=>c.command==='lookup_submission').length,{timeout:12000}).toBe(1);
  await expect(chat.locator('[data-cli-input]')).toHaveCount(1);
  await expect(input).toHaveValue('new');
  await page.evaluate(()=>Reflect.get(window,'oldResponse')());
  await expect(chat.locator('[data-role=send]')).toBeEnabled();
  await expect(input).toHaveValue('new');
  const ops=await calls();
  expect(ops.filter(c=>c.command==='submit_execution')).toHaveLength(1);
  expect(ops.filter(c=>c.command==='watch_execution')).toHaveLength(1);
  expect(errors).toEqual([]);
});
