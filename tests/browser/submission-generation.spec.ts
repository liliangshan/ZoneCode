import {expect, test, type Page} from '@playwright/test';
import {desktopQueue} from './desktopQueue';

type Pause = 'manual'|'attachment'|'failed'|'restarted';
type Mode = Pause|'miss'|'late'|'timeout'|'error'|'wrongArea'|'wrongGeneration'|'foreignView'|'remount'|'resumeFailed'|'resumeRestarted';

// Keep the real window ledger, runtime poll, shared iframe and file handles.
// Only the native boundary is simulated. Never capture the request payload.
async function setup(page:Page, mode:Mode, saved=false) {
  const ui=await desktopQueue(page,saved?'draft':true);
  const {input,chat}=ui;
  const frame=await page.locator('iframe').elementHandle();
  const pause=mode==='resumeFailed'?'failed':mode==='resumeRestarted'?'restarted':
    ['attachment','failed','restarted','manual'].includes(mode)?mode:null;
  await page.evaluate(({mode,pause})=>{
    const api=Reflect.get(window,'__TAURI_INTERNALS__'),invoke=api.invoke.bind(api);
    const paused=!!pause, resume=mode==='resumeFailed'||mode==='resumeRestarted';
    const badReceipt=mode==='wrongArea'||mode==='wrongGeneration';
    const stats={submits:0,queries:0,retries:0,changes:0,watches:0,stale:0,late:0,valid:false,
      fail:paused,retained:false};
    Reflect.set(window,'recovery',stats);
    const itemId=crypto.randomUUID(),resourceId=crypto.randomUUID(),executionId=crypto.randomUUID();
    let receipt:any;
    function state(){
      const {projectId,chatArea,queueId,generation}=receipt;
      const failed=stats.fail && !stats.retries;
      const execution=resume && stats.changes ? {projectId,chatArea,generation:generation+stats.retries,executionId} : undefined;
      return {projectId,chatArea,conversationId:queueId,generation:generation+stats.retries,execution,
        status:failed?'failed':execution?'running':'idle',executionReady:!failed,failure:failed?'preparation':null,
        cwd:'/fixture',pid:failed?null:23,recoveryPending:failed && paused,
        queueVersion:paused?(failed?2:3+stats.changes):badReceipt && stats.retries?3:1};
    }
    api.invoke=async(cmd:string,args:any)=>{
      if(cmd==='submit_execution'){
        const {projectId,chatArea,queueId,generation,submissionId,draftRevision,attachments}=args.input;
        if(++stats.submits>1){
          stats.retained=attachments.length===1 && !!attachments[0].base64 && submissionId!==receipt.submissionId &&
            generation===state().generation && queueId===receipt.queueId && projectId===receipt.projectId && chatArea===receipt.chatArea;
          throw 'DURABILITY_UNCERTAIN';
        }
        receipt={projectId,chatArea,queueId,generation,submissionId,draftRevision,itemId,version:2,kind:'saved',execution:null};
        if(mode==='late'){
          await new Promise<void>(done=>Reflect.set(window,'finishOld',done));
          stats.late++;return receipt;
        }
        throw 'DURABILITY_UNCERTAIN';
      }
      if(!receipt)return invoke(cmd,args);
      const current=state();
      if(cmd==='runtime_states')return [current];
      if(cmd==='retry_runtime'){
        if(!current.failure || args.generation!==current.generation || args.chatArea!=='main')throw 'STALE';
        stats.retries++;return state();
      }
      if(cmd==='load_area' && args.chatArea==='main'){
        const v=await invoke(cmd,args);
        if(mode==='foreignView' && stats.retries && !stats.valid)return {...v,chatArea:'parallel'};
        const held=paused && !stats.changes;
        const row={itemId,state:current.execution?'running':'waiting',revision:1,sequence:1,text:'example-'.repeat(28),
          ...(current.execution?{executionId,claimGeneration:current.generation}:{}),
          attachments:[{resourceId,name:'sample-'.repeat(18)+'file.txt'}],
          ...(mode==='attachment' && stats.retries?{failureReason:'attachment'}:{})};
        return {...v,queuePending:current.recoveryPending,queue:{queueId:receipt.queueId,version:current.queueVersion,
          paused:held && stats.retries?pause:null,items:held || current.execution?[row]:[]}};
      }
      if(cmd==='watch_execution'){
        stats.watches++;
        if(current.execution && args.execution.executionId===executionId && args.execution.generation===current.generation)return;
        stats.stale++;throw 'UNEXPECTED';
      }
      if(cmd!=='lookup_submission' && cmd!=='change_queue')return invoke(cmd,args);
      const target=args.target;
      if(target.projectId!==receipt.projectId || target.chatArea!=='main' || target.queueId!==receipt.queueId ||
          target.generation!==current.generation || current.failure){stats.stale++;throw 'STALE';}
      if(cmd==='change_queue'){
        const c=args.change;
        if(!paused || !stats.retries || stats.changes || (resume ? c.action!=='resume' || c.version!==3 :
            c.action!=='remove' || c.itemId!==itemId || c.revision!==1)){stats.stale++;throw 'STALE';}
        stats.changes++;return;
      }
      stats.queries++;
      if(args.submissionId!==receipt.submissionId){if(stats.submits===2)return null;stats.stale++;throw 'STALE';}
      if(!stats.retries)return null;
      if(current.execution)return {...receipt,execution:current.execution,observedVersion:current.queueVersion,disposition:'active'};
      if(mode==='remount'){
        if(stats.queries===2){
          await new Promise<void>(done=>Reflect.set(window,'finishLookup',done));
          stats.late++;
        }else await new Promise<void>(done=>Reflect.set(window,'finishCurrent',done));
        return null;
      }
      if(!stats.valid){
        if(mode==='error'||mode==='foreignView')throw 'READ_FAILED';
        if(mode==='timeout'){
          await new Promise<void>(done=>Reflect.set(window,'finishLookup',done));
          stats.late++;return null;
        }
        // All other evidence is a valid removal. Only the identity is wrong.
        if(badReceipt)return {...receipt,observedVersion:current.queueVersion,disposition:'removed',
          ...(mode==='wrongArea'?{chatArea:'parallel'}:{generation:current.generation})};
      }
      return paused?{...receipt,observedVersion:current.queueVersion,disposition:stats.changes?'removed':'waiting'}:null;
    };
  },{mode,pause});
  const stats=()=>page.evaluate(()=>Reflect.get(window,'recovery'));
  const chips=chat.locator('[data-role=attachments] .attachment-pill');
  const send=chat.locator('[data-role=send]'), hold=chat.locator('[data-submission-pending]');
  await input.evaluate(el=>{
    const files=new DataTransfer();files.items.add(new File(['sample'],'local.txt',{type:'text/plain'}));
    const event=new Event('drop',{bubbles:true,cancelable:true});Object.defineProperty(event,'dataTransfer',{value:files});el.dispatchEvent(event);
  });
  await expect(chips).toHaveCount(1);
  await input.fill('initial');await input.press('Enter');
  if(!pause){
    // Let the first successful miss arrive before the original writer retires.
    await expect(ui.action('reconnect')).toBeVisible({timeout:12000});
    await expect(hold).toHaveCount(1);await expect(send).toBeDisabled();
    expect(await stats()).toMatchObject({submits:1,queries:1,changes:0});
    await page.evaluate(()=>{Reflect.get(window,'recovery').fail=true;});
  }
  const retry=page.locator('.area-row .retry');await expect(retry).toBeVisible();
  await expect(hold).toHaveCount(1);await expect(send).toBeDisabled();
  if(!saved)await input.fill('edited');
  await expect(ui.action('remove')).toHaveCount(0);await expect(ui.action('pause')).toHaveCount(0);
  await retry.hover();await retry.click();
  const draft=saved?'initial':'edited';
  async function unlocked(watches=0){
    await expect(send).toBeEnabled();await expect(hold).toHaveCount(0);await expect(input).toBeEditable();
    await expect(input).toHaveValue(draft);await expect(chips).toHaveCount(1);
    expect(await frame?.evaluate(el=>el.isConnected)).toBe(true);
    expect(await stats()).toMatchObject({submits:1,retries:1,stale:0,watches});
    expect(ui.errors).toEqual([]);
  }
  return {...ui,stats,chips,hold,sendButton:send,unlocked,draft};
}

for(const mode of ['manual','attachment','failed','restarted'] as const) {
  test(`Z26 R-H3 ${mode}: manage only confirmed head without leaving the page`,async({page},info)=>{
    const {input,chat,queue,action,stats,hold,sendButton,unlocked}=await setup(page,mode,mode==='restarted');
    await expect(action('remove')).toBeVisible();await expect(action('begin')).toHaveCount(0);
    await expect(hold).toHaveCount(1);await expect(sendButton).toBeDisabled();
    if(mode==='attachment'){
      await expect(queue.locator('[data-attachment-error]')).toBeVisible();await expect(action('pause')).toHaveCount(0);
    }else await expect(action('pause')).toHaveText('继续');
    if(mode==='restarted')await expect(input).not.toBeEditable();
    await page.setViewportSize({width:320,height:880});
    await expect.poll(()=>chat.locator('[data-chat-view]').evaluate(el=>el.clientWidth)).toBe(320);
    await action('toggle').click();await expect(queue.locator('li')).toBeHidden();await action('toggle').click();
    await action('remove').hover();await expect(action('remove')).toBeInViewport({ratio:0.95});
    expect(await chat.locator('html,[data-chat-view],.task-queue,.task-queue li,.task-queue__bar').evaluateAll(els=>
      Math.max(...els.map(el=>el.scrollWidth-el.clientWidth)))).toBeLessThanOrEqual(1);
    if(mode==='manual'||mode==='attachment')await queue.screenshot({path:info.outputPath(`${mode}.png`)});
    expect(await stats()).toMatchObject({submits:1,changes:0,watches:0,queries:1});
    await action('remove').press('Enter');await expect(queue.locator('li')).toHaveCount(0);
    await unlocked();expect(await stats()).toMatchObject({changes:1,queries:2});
  });
}

for(const mode of ['resumeFailed','resumeRestarted'] as const) {
  test(`Z26 R-H3 ${mode}: explicit resume follows only the new execution`,async({page})=>{
    const {action,stats,sendButton,queue,unlocked}=await setup(page,mode);
    await expect(action('pause')).toHaveText('继续');await expect(sendButton).toBeDisabled();
    expect(await stats()).toMatchObject({submits:1,queries:1,changes:0,watches:0});
    await action('pause').click();await expect(queue.locator('li[data-state=running]')).toHaveCount(1);
    await expect.poll(stats).toMatchObject({submits:1,queries:2,changes:1,watches:1});
    await unlocked(1);
  });
}

test('Z26 R-H3 a disposed lookup cannot release the returning mount',async({page})=>{
  const {input,stats,hold,chips,sendButton,draft,errors}=await setup(page,'remount');
  await page.waitForFunction(()=>!!Reflect.get(window,'finishLookup'));
  await page.locator('[data-area=parallel]').click();await expect(input).toHaveValue('');
  await expect(hold).toHaveCount(0);await expect(chips).toHaveCount(0);
  await page.locator('[data-area=main]').click();await expect(input).toHaveValue(draft);
  await page.waitForFunction(()=>!!Reflect.get(window,'finishCurrent'));
  await page.evaluate(()=>Reflect.get(window,'finishLookup')());
  await expect.poll(async()=>(await stats()).late).toBe(1);
  await expect(hold).toHaveCount(1);await expect(sendButton).toBeDisabled();
  await page.evaluate(()=>Reflect.get(window,'finishCurrent')());
  await expect(hold).toHaveCount(0);await expect(sendButton).toBeEnabled();
  await expect(input).toHaveValue(draft);await expect(chips).toHaveCount(1);
  expect(await stats()).toMatchObject({submits:1,queries:3,retries:1,changes:0,watches:0,stale:0});
  expect(errors).toEqual([]);
});

test('Z26 R-H3 a new generation must not reuse a stale same-version view on a failed read',async({page})=>{
  const {action,stats,hold,sendButton,unlocked}=await setup(page,'foreignView');
  await expect(action('reconnect')).toBeVisible({timeout:8000});
  await expect(hold).toHaveCount(1);await expect(sendButton).toBeDisabled();
  expect(await stats()).toMatchObject({submits:1,queries:1,changes:0,watches:0});
  await page.evaluate(()=>{Reflect.get(window,'recovery').valid=true;});
  await action('reconnect').click();await unlocked();
  expect(await stats()).toMatchObject({queries:2,changes:0});
});

for(const mode of ['miss','late','timeout','error','wrongArea','wrongGeneration'] as const) {
  test(`Z26 R-H3 ${mode}: retired submission unlocks only on an authoritative miss`,async({page})=>{
    const {input,action,stats,chips,hold,sendButton,unlocked,draft}=await setup(page,mode,mode==='miss');
    if(mode!=='miss' && mode!=='late'){
      await expect.poll(async()=>(await stats()).queries).toBe(2);
      if(mode==='timeout')await expect(action('reconnect')).toHaveCount(0);
      await expect(action('reconnect')).toBeVisible({timeout:8000});
      await expect(hold).toHaveCount(1);await expect(sendButton).toBeDisabled();
      await input.press('Enter');await expect(input).toHaveValue(draft);
      if(mode==='timeout'){
        await page.evaluate(()=>Reflect.get(window,'finishLookup')());
        await expect.poll(async()=>(await stats()).late).toBe(1);
        await expect(hold).toHaveCount(1);await expect(sendButton).toBeDisabled();
      }
      expect(await stats()).toMatchObject({submits:1,queries:2,changes:0,watches:0});
      await page.evaluate(()=>{Reflect.get(window,'recovery').valid=true;});
      await action('reconnect').click();
    }
    await unlocked();
    expect(await stats()).toMatchObject({changes:0,queries:mode==='miss'||mode==='late'?2:3});
    await page.locator('[data-area=parallel]').click();await expect(input).toHaveValue('');await expect(chips).toHaveCount(0);
    await page.locator('[data-area=main]').click();await expect(input).toHaveValue(draft);await expect(chips).toHaveCount(1);
    await expect(sendButton).toBeEnabled();expect((await stats()).submits).toBe(1);
    if(mode==='late'){
      // The only second call is a new user action. The old receipt cannot
      // settle even a same-queue draft while its own generation is invalid.
      await input.press('Enter');await expect(hold).toHaveCount(1);
      await page.evaluate(()=>Reflect.get(window,'finishOld')());
      await expect.poll(stats).toMatchObject({submits:2,late:1,retained:true,queries:3,changes:0,watches:0});
      await expect(input).toHaveValue(draft);await expect(chips).toHaveCount(1);await expect(sendButton).toBeDisabled();
    }
  });
}
