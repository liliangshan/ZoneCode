import { test, expect, type Page } from '@playwright/test';
import { desktop } from './executionDesktop';
import { desktopQueue } from './desktopQueue';
import { confirmsDisposition, scopedDecisions } from '../../src/bridge/reviewEvidence';
import type { AreaView, ReviewDecision } from '../../src/bridge/storage';
import type { RuntimeState } from '../../src/shell/projects';

for(const move of ['stay','before','after','late','lateAfterRetry'])test(`Z20 pending Begin lease on return ${move}`,async({page})=>{
  const {queue,action,send,finish,calls,input,errors}=await desktopQueue(page);
  await send('A');await send('B');await action('pause').click();await expect(action('pause')).toHaveText('继续');
  await finish('succeeded');await expect(queue.locator('li')).toHaveCount(1);await input.fill('保留草稿');
  const late=move.startsWith('late');
  await page.evaluate(delayBeginError=>{Object.assign(Reflect.get(window,'fifo'),{pendingBegin:true,delayBeginError});},late);
  await action('begin').click();
  const retry=page.locator('.area-row .retry'),edit=queue.locator('textarea');
  if(late)await page.waitForFunction(()=>!!Reflect.get(window,'fifo').finishBegin);
  else {
    await expect(retry).toBeVisible();await expect(edit).toHaveCount(0);await expect(action('begin')).toHaveCount(0);
  }
  if(move!=='stay') {await page.locator('[data-area=parallel]').click();await expect(input).toHaveValue('');}
  if(move==='late')await page.evaluate(()=>Reflect.get(window,'fifo').finishBegin());
  if(move==='after'||late)await retry.click();
  if(move!=='stay'){await page.locator('[data-area=main]').click();await expect(input).toHaveValue('保留草稿');}
  if(move==='lateAfterRetry')await page.evaluate(()=>Reflect.get(window,'fifo').finishBegin());
  if(move==='before'||move==='stay')await retry.click();
  await expect(edit).toHaveValue('B');await edit.fill('仅编辑');await action('cancel').click();
  await expect(action('begin')).toBeVisible();await expect(action('pause')).toHaveText('继续');
  const changes=(await calls()).filter(c=>c.command==='change_queue').map(c=>c.change);
  expect(changes.map(c=>c.action)).toEqual(['pause','begin','cancel']);expect(changes[2].editorId).toBe(changes[1].editorId);
  await expect(input).toHaveValue('保留草稿');expect(errors).toEqual([]);
});

for (const fault of ['failDetach','otherEditor','wrongRevision']) test(`Z20 lease read-back ${fault}`,async({page})=>{
  const {queue,action,send,finish,calls,input,errors}=await desktopQueue(page);
  await send('A');await send('B');await action('pause').click();await expect(action('pause')).toHaveText('继续');
  await finish('succeeded');await expect(queue.locator('li')).toHaveCount(1);await input.fill('原草稿');
  await page.evaluate(key=>{Object.assign(Reflect.get(window,'fifo'),{pendingBegin:true,[key]:true});},fault);
  await action('begin').click();await page.locator('.area-row .retry').click();
  const edit=queue.locator('textarea');
  await expect(queue.locator('[data-state=editing]')).toHaveCount(1);
  if(fault==='failDetach'){
    await expect(edit).toHaveValue('B');
    await page.locator('[data-area=parallel]').click();await expect(input).toHaveValue('');
    await page.locator('[data-area=main]').click();await expect(input).toHaveValue('原草稿');
    await expect(edit).toHaveValue('B');await action('cancel').click();await expect(action('begin')).toBeVisible();
  }else{
    await expect(edit).toHaveCount(0);await expect(action('cancel')).toHaveCount(0);await expect(action('save')).toHaveCount(0);
  }
  const changes=(await calls()).filter(c=>c.command==='change_queue').map(c=>c.change.action);
  expect(changes).toEqual(fault==='failDetach'?['pause','begin','detach','cancel']:['pause','begin']);
  expect(errors).toEqual([]);
});

async function mount(page:Page, options:Record<string,unknown>) {
  await page.addInitScript(()=>{
    if(window===top)return;
    Object.defineProperty(window,'startChat',{configurable:true,set(start){
      Object.defineProperty(window,'startChat',{value:(...args:unknown[])=>{
        const ui=start(...args),receive=ui.receive;
        ui.receive=(m:any)=>{
          if(m.type==='queue/snapshot') Reflect.set(window,'turns',m.snapshot?.keptSteps?.map((k:any)=>k.turn)??[]);
          return receive(m);
        };return ui;
      }});
    }});
  });
  const d=await desktop(page);
  await page.evaluate(o=>Object.assign(Reflect.get(window,'probe'),{loss:true,misses:0,...o}),options);
  await d.submit();await d.input.fill('保留草稿');
  const row=d.chat.locator('[data-role=assistant]'),enabled=d.chat.locator('[data-cli-input]');
  const remount=async()=>{
    await page.locator('[data-area=parallel]').click();await expect(d.input).toHaveValue('');
    await page.locator('[data-area=main]').click();await expect(d.input).toHaveValue('保留草稿');
  };
  const turns=()=>d.chat.locator('body').evaluate(el=>Reflect.get(el.ownerDocument.defaultView!,'turns'));
  return {...d,row,enabled,remount,turns};
}

test('Z20 unconfirmed terminal hides final until confirmed',async({page},info)=>{
  const {chat,row,push,enabled,remount,errors,calls}=await mount(page,{structured:true});
  await push({type:'text',segment:0,delta:'候选片段'});
  await page.evaluate(()=>Reflect.get(window,'probe').pendingSuccess());
  const retry=page.locator('.area-row .retry');await expect(retry).toBeVisible();
  for(const reload of [false,true]){
    if(reload)await remount();
    await expect(enabled).toHaveCount(0);
    if(!reload) await expect(row).toContainText('候选片段');
    await expect(chat.locator('[data-task-phase=succeeded]')).toHaveCount(0);
    await expect(chat.locator('[data-final-part],.task-final-copy')).toHaveCount(0);
  }
  await page.screenshot({path:info.outputPath('pending.png')});
  await retry.click();await expect(enabled).toHaveCount(1);await expect(row).toHaveAttribute('data-task-phase','succeeded');
  await expect(chat.locator('.task-final-copy')).toHaveCount(1);await expect(row).toContainText('候选片段');
  await page.screenshot({path:info.outputPath('confirmed.png')});
  expect((await calls()).filter(c=>c.command==='change_queue')).toHaveLength(0);expect(errors).toEqual([]);
});

test('Z21 dispositions require the retired item, actual pause and original generation',()=>{
  type Open = Extract<AreaView,{state:'open'}>;
  const target = {projectId:'project',chatArea:'main'} as const;
  const claim = {...target,generation:3,executionId:'old'};
  const item = {itemId:'task',state:'unknown',executionId:'old',revision:3,sequence:1,text:'',attachments:[],
    displayAnchor:'anchor',displayTurn:2,flowDone:1,flowStatus:{stepId:'step',reason:'review',requiresReview:true,retriesUsed:0}} as const;
  const original = {...claim,queueId:'queue',version:9,itemId:item.itemId,item:{...item,attachments:[]},anchor:item.displayAnchor,turn:2};
  const stop:ReviewDecision = {...claim,queueId:'queue',format:1,submissionId:'submission',itemId:'task',action:'stop',version:10};
  const view:Open = {...target,state:'open',messages:[],draft:{text:'',attachments:[]},queue:{queueId:'queue',version:10,paused:'manual',items:[]},
    reviewDecision:stop,reviewDecisions:[stop]};
  const runtime:RuntimeState = {...target,conversationId:'queue',queueVersion:10,generation:4,status:'idle',executionReady:true,failure:null,cwd:null,pid:null};
  const check=(saved:Open,state=runtime)=>confirmsDisposition(saved,state,original);
  expect(check(view)).toBe(true);
  const later={...stop,version:11,executionId:'second',itemId:'next',submissionId:'other'};
  const both={...view,queue:{...view.queue,version:11},reviewDecisions:[stop,later]};
  expect(scopedDecisions(both)).toEqual([]);
  expect(scopedDecisions({...both,reviewDecision:later})).toEqual([stop,later]);
  const completed={...target,generation:4,executionId:'completed'};
  for(const outcome of ['succeeded','failed','cancelled'] as const) {
    expect(check(view,{...runtime,execution:completed,outcome})).toBe(true);
    expect(check(view,{...runtime,execution:{...completed,generation:2},outcome})).toBe(false);
    expect(check(view,{...runtime,execution:{...completed,executionId:'old'},outcome})).toBe(false);
  }
  expect(check(view,{...runtime,execution:completed,outcome:'unknown'})).toBe(false);
  const unpaused={...view,queue:{...view.queue,paused:null}};
  expect(check(unpaused)).toBe(false);
  expect(check({...unpaused,queue:{...unpaused.queue,version:11}},{...runtime,queueVersion:11})).toBe(true);
  for(const state of [{generation:2},{execution:claim},{executionReady:false},{queueVersion:9},{recoveryPending:true},
    {failure:'exited' as const},{conversationId:'other'},{status:'running' as const}])expect(check(view,{...runtime,...state})).toBe(false);
  for(const row of [{...original.item,executionId:'other'},{...original.item,itemId:'other'}]){
    expect(check({...view,queue:{...view.queue,items:[row]}})).toBe(false);
  }
  const keep:ReviewDecision = {...stop,action:'retryStep',turn:2,flowDone:1,stepId:'step',anchorId:'anchor'};
  const earlier={...keep,turn:1,executionId:'first',version:9};
  const ordered={...view,reviewDecision:undefined,reviewDecisions:[earlier,keep]};
  expect(scopedDecisions(ordered)).toEqual([earlier,keep]);
  for (const invalid of [{turn:3},{turn:2},{anchorId:'another'},{submissionId:'other'},{itemId:'other'}]) {
    expect(scopedDecisions({...ordered,reviewDecisions:[{...earlier,...invalid},keep]})).toEqual([]);
  }
  expect(scopedDecisions({...ordered,reviewDecisions:[{...stop,version:9,executionId:'first'},keep]})).toEqual([]);
  const head={...original.item,state:'waiting' as const,executionId:undefined};
  const saved:Open={...view,reviewDecision:keep,reviewDecisions:[keep],queue:{...view.queue,items:[head]}};
  expect(check(saved)).toBe(true);
  for(const position of [{flowDone:2,stepId:'step'},{flowDone:1,stepId:'other'}]) {
    expect(confirmsDisposition(saved,runtime,{...original,item:undefined,position})).toBe(false);
  }
  for(const row of [{...head,executionId:'claimed'},{...head,displayTurn:3},{...head,flowDone:2},
      {...head,displayAnchor:'other'},{...head,flowStatus:{...head.flowStatus,stepId:'other'}}]){
    expect(check({...saved,queue:{...saved.queue,items:[row]}})).toBe(false);
  }
  for(const change of [{queuePending:true},{reviewDecision:stop},{reviewDecisions:[{...keep,generation:4}]},
    {reviewDecisions:[{...keep,extra:1}]},{reviewDecisions:[{...keep,submissionId:undefined}]}]){
    expect(scopedDecisions({...saved,...change})).toEqual([]);
  }
  expect(check({...saved,reviewDecision:{...keep,generation:4},reviewDecisions:[{...keep,generation:4}]})).toBe(false);
});

for(const mode of ['different','twice','generation','raceTwice','missing','reverse','duplicate','wrongVersion'])test(`Z21 external decision ${mode}`,async({page},info)=>{
  const {chat,enabled,push,calls,errors,remount}=await mount(page,{});
  const hold=chat.locator('[data-queue-action=hold]');
  if(mode==='generation')await page.evaluate(()=>Object.assign(Reflect.get(window,'probe'),{recoverHeld:true,failed:true,unconfirmed:true}));
  await push({type:'terminal',outcome:'unknown'});
  if(mode==='generation'){const retry=page.locator('.area-row .retry');await retry.click();await expect(retry).toHaveCount(0);}
  await expect(hold).toBeVisible();await expect(enabled).toHaveCount(0);
  const local=['different','raceTwice','wrongVersion'].includes(mode),invalid=['reverse','duplicate','missing','wrongVersion'].includes(mode);
  await page.evaluate(({mode,local,invalid})=>{
    const p=Reflect.get(window,'probe');if(invalid)p.invalidList=mode;
    if(local)p.racing=mode==='different'?'review':mode==='wrongVersion'?'wrongVersion':'twice';else if(mode==='generation')p.elsewhere('stop');else p.laterReview();
  },{mode,local,invalid});
  if(local)await hold.click();
  if(invalid){
    const read=chat.locator('[data-queue-action=reconnect]');await expect(read).toHaveAccessibleName('重新读取',{timeout:9500});
    await expect(enabled).toHaveCount(0);await page.evaluate(()=>{
      const p=Reflect.get(window,'probe');if(p.invalidList==='wrongVersion')p.decisions[0].version--;
      delete p.invalidList;
    });await read.click();
  }
  await expect(enabled).toHaveCount(1,{timeout:8000});
  expect(await page.evaluate(()=>Reflect.get(window,'probe').externalChanges)).toBe(['different','generation'].includes(mode)?1:2);
  if(!invalid)await page.screenshot({path:info.outputPath(`decision-${mode}.png`)});
  await remount();await expect(enabled).toHaveCount(1);
  expect((await calls()).filter(c=>c.command==='change_queue')).toHaveLength(Number(local));expect(errors).toEqual([]);
});

test('Z21 healthy retry rechecks an external review seen while failed',async({page})=>{
  const {chat,enabled,push,calls,errors,input}=await mount(page,{});
  await push({type:'terminal',outcome:'unknown'});
  await expect(chat.locator('[data-queue-action=hold]')).toBeVisible();
  await page.evaluate(()=>{const p=Reflect.get(window,'probe');p.failed=true;p.elsewhere();});
  await expect.poll(()=>page.evaluate(()=>Reflect.get(window,'probe').externalRead??0)).toBeGreaterThan(0);
  await expect(enabled).toHaveCount(0);
  await page.locator('.area-row .retry').click();
  await expect(enabled).toHaveCount(1);
  await expect(input).toHaveValue('保留草稿');
  expect((await calls()).filter(c=>c.command==='change_queue')).toHaveLength(0);
  expect(errors).toEqual([]);
});

for(const mode of ['keep','stop','generationTail'])test(`Z21 conflicting step disposition ${mode}`,async({page},info)=>{
  const {chat,row,enabled,push,calls,remount,turns,errors}=await mount(page,{structured:true,gap:true,saveHeld:true});
  await push({type:'text',segment:0,delta:'前驱'});await push({type:'taskState',phase:'betweenSteps'});await push({type:'terminal',outcome:'succeeded'});
  await expect.poll(async()=>(await calls()).filter(c=>c.command==='watch_execution').length).toBe(2);
  await push({type:'text',segment:0,delta:'保存正文'});await push({type:'taskState',phase:'review'});
  if(mode==='generationTail')await page.evaluate(()=>Object.assign(Reflect.get(window,'probe'),{recoverHeld:true,failed:true,unconfirmed:true}));
  await push({type:'terminal',outcome:'unknown'});
  if(mode==='generationTail')await page.locator('.area-row .retry').click();
  const keep=chat.locator('[data-queue-action=retry-step]');await expect(keep).toBeVisible();
  await expect(enabled).toHaveCount(0);
  if(mode==='generationTail')await page.evaluate(()=>{const p=Reflect.get(window,'probe');p.keepElsewhere();p.appendTail();});
  else {
    await page.evaluate(m=>{Reflect.get(window,'probe').racing=m;},mode);
    await (mode==='keep'?chat.locator('[data-queue-action=hold]'):keep).click();
  }
  await expect(enabled).toHaveCount(1,{timeout:8000});await expect(keep).toHaveCount(0);
  if(mode!=='stop'){
    await expect(row).toHaveAttribute('data-task-phase','paused');await expect.poll(turns).toEqual([2]);
    if(mode==='generationTail')await expect(chat.locator('.task-queue li')).toHaveCount(2);
  } else await expect(chat.locator('.task-queue li')).toHaveCount(0);
  await expect(row).toContainText('保存正文');await expect(row.locator('[data-final-part],.task-final-copy')).toHaveCount(0);
  await page.screenshot({path:info.outputPath(`step-${mode}.png`)});
  await remount();await expect(enabled).toHaveCount(1);
  if(mode!=='stop')await expect(row).toHaveAttribute('data-task-phase','paused');
  expect(await page.evaluate(()=>Reflect.get(window,'probe').externalChanges)).toBe(1);
  expect((await calls()).filter(c=>c.command==='change_queue')).toHaveLength(Number(mode!=='generationTail'));expect(errors).toEqual([]);
});

for(const saved of [false,true]) for(const proof of ['valid','missing','wrong']) {
  const name=!saved && proof==='valid' ? 'Z21 missed terminal and external keep between polls retain live-only text'
    : `Z21 missed terminal and external keep saved=${saved} proof=${proof}`;
  test(name,async({page})=>{
    const {chat,row,enabled,input,push,calls,errors,remount,turns}=await mount(page,{structured:true,gap:true,saveHeld:saved});
    await push({type:'text',segment:0,delta:'前驱'});
    await push({type:'taskState',phase:'betweenSteps'});
    await push({type:'terminal',outcome:'succeeded'});
    await expect.poll(async()=>(await calls()).filter(c=>c.command==='watch_execution').length).toBe(2);
    const body=saved?'保存正文':'临时片段';
    await push({type:'text',segment:0,delta:body});await expect(row).toContainText(body);
    await page.evaluate(proof=>{
      const p=Reflect.get(window,'probe');p.silentHold();p.keepElsewhere();
      if(proof==='missing')p.noDecision=true;
      if(proof==='wrong')p.badDecision={generation:p.current().generation-1};
    },proof);
    if(proof!=='valid'){
      const read=chat.locator('[data-queue-action=reconnect]');
      await expect(read).toHaveAccessibleName('重新读取');await expect(enabled).toHaveCount(0);
      await expect(chat.locator('[data-state=unread]')).toContainText('状态待读取');
      await expect(chat.locator('[data-state=running],[data-queue-action=stop]')).toHaveCount(0);
      await expect(row).toHaveAttribute('data-task-phase','review');await expect(row).toContainText(body);
      await expect(chat.locator('[data-queue-action=retry-step],.task-final-copy')).toHaveCount(0);
      await page.evaluate(()=>Object.assign(Reflect.get(window,'probe'),{noDecision:false,badDecision:undefined}));
      await read.click();await expect(read).toHaveCount(0);
    }
    await expect(row).toHaveAttribute('data-task-phase','paused');await expect.poll(turns).toEqual([2]);
    await expect(row).toHaveAttribute('data-pending','false');await expect(row).toContainText(body);
    await expect(enabled).toHaveCount(1);await expect(input).toHaveValue('保留草稿');
    await remount();await expect(row).toHaveAttribute('data-task-phase','paused');
    if(saved)await expect(row).toContainText(body);else await expect(row).not.toContainText(body);
    expect((await calls()).map(c=>c.command)).toEqual(['submit_execution','watch_execution','watch_execution']);
    expect(errors).toEqual([]);
  });
}

test('Z21 remount binds the original claim after retry with no live runtime owner',async({page})=>{
  const {chat,enabled,push,remount,input,calls,errors}=await mount(page,{structured:true,gap:true,saveHeld:true});
  await push({type:'text',segment:0,delta:'前驱'});await push({type:'taskState',phase:'betweenSteps'});await push({type:'terminal',outcome:'succeeded'});
  await expect.poll(async()=>(await calls()).filter(c=>c.command==='watch_execution').length).toBe(2);
  await page.evaluate(()=>Object.assign(Reflect.get(window,'probe'),{recoverHeld:true,failed:true,unconfirmed:true}));
  await push({type:'terminal',outcome:'unknown'});await page.locator('.area-row .retry').click();
  const keep=chat.locator('[data-queue-action=retry-step]');
  await expect(keep).toBeVisible();await remount();await expect(keep).toBeVisible();
  await page.evaluate(()=>{const p=Reflect.get(window,'probe');p.noDecision=true;p.keepElsewhere();});
  const read=chat.locator('[data-queue-action=reconnect]');
  await expect(read).toHaveAccessibleName('重新读取',{timeout:9500});await expect(enabled).toHaveCount(0);
  await page.evaluate(()=>{Reflect.get(window,'probe').noDecision=false;});await read.click();
  await expect(enabled).toHaveCount(1);await expect(input).toHaveValue('保留草稿');
  expect((await calls()).filter(c=>c.command==='change_queue')).toHaveLength(0);expect(errors).toEqual([]);
});

test('Z21 lost terminal survives a pending barrier and generation change',async({page})=>{
  const {chat,row,enabled,push,input,calls,errors}=await mount(page,{structured:true,gap:true});
  await push({type:'text',segment:0,delta:'前驱'});await push({type:'taskState',phase:'betweenSteps'});await push({type:'terminal',outcome:'succeeded'});
  await expect.poll(async()=>(await calls()).filter(c=>c.command==='watch_execution').length).toBe(2);
  await push({type:'text',segment:0,delta:'未保存的实时正文'});await expect(row).toContainText('未保存的实时正文');
  await page.evaluate(()=>{const p=Reflect.get(window,'probe');Object.assign(p,{recoverHeld:true,failed:true,unconfirmed:true});p.silentHold();});
  await page.locator('.area-row .retry').click();
  const keep=chat.locator('[data-queue-action=retry-step]');await expect(keep).toBeVisible();
  await expect(enabled).toHaveCount(0);await expect(row).toHaveAttribute('data-task-phase','review');
  await page.evaluate(()=>Reflect.get(window,'probe').keepElsewhere());
  await expect(enabled).toHaveCount(1);await expect(row).toHaveAttribute('data-task-phase','paused');
  await expect(row).toContainText('未保存的实时正文');await expect(input).toHaveValue('保留草稿');
  expect((await calls()).filter(c=>c.command==='change_queue')).toHaveLength(0);expect(errors).toEqual([]);
});

test('Z21 legacy reviewed attempt is not an ordinary paused checkpoint',async({page})=>{
  const {chat,row,enabled,push,calls,errors}=await mount(page,{structured:true,gap:true,saveHeld:true,legacyKeep:true});
  await push({type:'text',segment:0,delta:'前驱'});await push({type:'taskState',phase:'betweenSteps'});await push({type:'terminal',outcome:'succeeded'});
  await expect.poll(async()=>(await calls()).filter(c=>c.command==='watch_execution').length).toBe(2);
  await push({type:'text',segment:0,delta:'保存正文'});await expect(row).toContainText('保存正文');
  await page.evaluate(()=>{const p=Reflect.get(window,'probe');p.silentHold();p.keepElsewhere();p.noDecision=true;});
  const read=chat.locator('[data-queue-action=reconnect]');await expect(read).toHaveAccessibleName('重新读取');
  await expect(enabled).toHaveCount(0);await expect(row).toHaveAttribute('data-task-phase','review');
  await page.evaluate(()=>{Reflect.get(window,'probe').noDecision=false;});await read.click();
  await expect(enabled).toHaveCount(1);await expect(row).toHaveAttribute('data-task-phase','paused');
  expect((await calls()).filter(c=>c.command==='change_queue')).toHaveLength(0);expect(errors).toEqual([]);
});

test('Z22 first lost reply pauses without manufacturing saved history',async({page},info)=>{
  const {chat,row,enabled,push,input,calls,remount,errors}=await mount(page,{structured:true,gap:true,firstGap:true});
  await push({type:'text',segment:0,delta:'首轮临时正文'.repeat(18)});await expect(row).toContainText('首轮临时正文');
  await push({type:'terminal',outcome:'unknown'});await expect(row).toHaveAttribute('data-task-phase','review');
  const revision=await row.getAttribute('data-task-revision');
  await page.setViewportSize({width:320,height:880});await page.emulateMedia({colorScheme:'light'});
  await expect.poll(()=>chat.locator('[data-chat-view]').evaluate(el=>el.clientWidth)).toBe(320);
  const keep=chat.locator('[data-queue-action=retry-step]'),toggle=row.locator('.task-process__toggle');
  await keep.hover();await expect(keep).toBeInViewport({ratio:1});await keep.press('Enter');await expect(enabled).toHaveCount(1);
  await expect(row).toHaveAttribute('data-task-phase','paused',{timeout:2500});await expect(row).toHaveAttribute('data-task-revision',revision!);
  await expect(row).toContainText('首轮临时正文');await expect(input).toHaveValue('保留草稿');
  await toggle.hover();await toggle.press('Space');await expect(toggle).toHaveAttribute('aria-expanded','false');
  await toggle.press('Enter');await expect(toggle).toHaveAttribute('aria-expanded','true');
  const overflow=await chat.locator('[data-chat-view],.task-queue,.task-queue__bar,.task-queue__actions,[data-role=assistant]').evaluateAll(els=>Math.max(...els.map(el=>el.scrollWidth-el.clientWidth)));
  expect(overflow).toBe(0);await page.screenshot({path:info.outputPath('first-keep.png')});
  await expect(chat.locator('[data-final-part],.task-final-copy')).toHaveCount(0);
  await page.setViewportSize({width:1120,height:780});await remount();await expect(row).toHaveCount(0);
  expect((await calls()).filter(c=>c.command==='change_queue')).toHaveLength(1);expect(errors).toEqual([]);
});

for(const switchArea of [false,true])test(`Z22 two missing replies before plan creation remount=${switchArea}`,async({page},info)=>{
  const {chat,row,enabled,push,input,calls,remount,errors,turns}=await mount(page,{structured:true,gap:true,firstGap:true});
  for (const turn of [1,2]) {
    await expect.poll(async()=>(await calls()).filter(c=>c.command==='watch_execution').length).toBe(turn);
    const body=`第${turn}轮临时正文`;
    await push({type:'text',segment:0,delta:body});await expect(row).toContainText(body);
    await push({type:'terminal',outcome:'unknown'});await expect(row).toHaveAttribute('data-task-phase','review');
    const revision=await row.getAttribute('data-task-revision');
    await chat.locator('[data-queue-action=retry-step]').click();
    await expect(enabled).toHaveCount(1);await expect.poll(turns).toEqual(turn===1?[1]:[1,2]);
    await expect(row).toHaveAttribute('data-task-phase','paused',{timeout:2500});
    await expect(row).toHaveAttribute('data-task-revision',revision!);await expect(row).toHaveAttribute('data-pending','false');
    await expect(row).toContainText(body);await expect(input).toHaveValue('保留草稿');
    await expect(chat.locator('[data-final-part],.task-final-copy,[data-role=flow-countdown]')).toHaveCount(0);
    if(turn===1){
      if(switchArea){await remount();await expect(row).toHaveCount(0);}
      await input.fill('');await chat.locator('[data-queue-action=pause]').click();
      await chat.locator('[data-role=task-restore-continue]').click();await expect(input).toHaveValue(/@llsccai-continue/);
      await input.press('Enter');await input.fill('保留草稿');
    }
  }
  if(switchArea)await expect(row).not.toContainText('第1轮临时正文');else await expect(row).toContainText('第1轮临时正文');
  await page.screenshot({path:info.outputPath('double-keep.png')});
  await remount();await expect(row).toHaveCount(0);await expect(enabled).toHaveCount(1);
  expect((await calls()).map(c=>c.args.change?.action??c.command)).toEqual(['submit_execution','watch_execution','retryStep','resumeFlow','watch_execution','retryStep']);
  expect(errors).toEqual([]);
});

test('Z21 missed terminal accepts an ordinary paused checkpoint without a review',async({page})=>{
  const {row,enabled,input,calls,errors,turns}=await mount(page,{structured:true,park:true});
  await expect.poll(async()=>(await calls()).filter(c=>c.command==='watch_execution').length).toBe(1);
  await page.evaluate(()=>{
    const p=Reflect.get(window,'probe');p.detach();p.push({type:'text',segment:0,delta:'已保存的检查点'});
    p.push({type:'taskState',phase:'betweenSteps'});p.push({type:'terminal',outcome:'succeeded'});p.pauseNow();
  });
  await expect(row).toHaveAttribute('data-task-phase','paused');await expect(row).toContainText('已保存的检查点');
  await expect(enabled).toHaveCount(1);await expect(input).toHaveValue('保留草稿');expect(await turns()).toEqual([]);
  expect((await calls()).map(c=>c.command)).toEqual(['submit_execution','watch_execution']);expect(errors).toEqual([]);
});

for(const mode of ['lost','silent','append','two'])test(`Z22 retained phase ${mode}`,async({page},info)=>{
  const two=mode==='two',saved=two||mode==='append';
  const {chat,row,enabled,input,push,calls,remount,turns,errors}=await mount(page,{structured:true,gap:true,saveHeld:saved,middle:two,tailGap:two});
  await push({type:'text',segment:0,delta:'前驱'});await push({type:'taskState',phase:'betweenSteps'});await push({type:'terminal',outcome:'succeeded'});
  for(const n of two?[2,3]:[2]){
    const persisted=saved && n===2,body=persisted?'保存正文':'临时片段';
    await expect.poll(async()=>(await calls()).filter(c=>c.command==='watch_execution').length).toBe(n);
    await push({type:'text',segment:0,delta:body});await expect(row).toContainText(body);
    if(mode==='silent')await page.evaluate(()=>Reflect.get(window,'probe').silentHold());
    else {if(persisted)await push({type:'taskState',phase:'review'});await push({type:'terminal',outcome:'unknown'});}
    const button=chat.locator('[data-queue-action=retry-step]');await expect(button).toBeVisible();await expect(row).toHaveAttribute('data-task-phase','review');
    const rev=await row.getAttribute('data-task-revision');if(!persisted)expect(rev).toBe(`${n}000003`);
    await button.click();await expect(row).toHaveAttribute('data-task-phase','paused',{timeout:2500});await expect(enabled).toHaveCount(1);
    await expect(row).toHaveAttribute('data-pending','false');await expect(row).toHaveAttribute('data-task-revision',rev!);await expect(row).toContainText(body);
    await expect(chat.locator('[data-final-part],.task-final-copy,[data-role=flow-countdown]')).toHaveCount(0);
    if(mode==='append'){await page.evaluate(()=>Reflect.get(window,'probe').appendTail());await expect(chat.locator('.task-queue li')).toHaveCount(2);await expect.poll(turns).toEqual([2]);}
    if(n===3)await expect.poll(turns).toEqual([2,3]);
    await page.screenshot({path:info.outputPath(`retained-${n}.png`)});
    await remount();await expect(row).toHaveAttribute('data-task-phase','paused');await expect(row).not.toContainText('临时片段');
    if(saved)await expect(row).toContainText('保存正文');
    if(two && n===2){await input.fill('');await chat.locator('[data-queue-action=pause]').click();await chat.locator('[data-role=task-restore-continue]').click();await expect(input).toHaveValue(/@llsccai-continue/);await input.press('Enter');await input.fill('保留草稿');}
  }
  expect((await calls()).filter(c=>c.command==='change_queue' && c.args.change.action==='retryStep')).toHaveLength(two?2:1);expect(errors).toEqual([]);
});
