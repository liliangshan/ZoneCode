import { expect, test, type Page } from '@playwright/test';
import { languages } from '../../src/i18n/index.ts';
import { desktopQueue } from './desktopQueue';

type Pause = 'stopped' | 'noProgress';
type Mode = 'retry' | 'read' | 'late' | 'receipt' | 'same' | 'remount' | 'planning' | 'bound' | 'stale';

// One real window, ledger and iframe. Only the native IPC is substituted. Never retain payloads.
async function scenario(page: Page, pause: Pause, mode: Mode = 'retry', language = 'zh-cn', saved = false) {
  if (mode==='late') await page.clock.install();
  await page.addInitScript(() => {
    if (window === top) return;
    Object.defineProperty(window, 'startChat', { configurable:true, set(start) {
      Object.defineProperty(window, 'startChat', { value(host:any, ...rest:unknown[]) {
        const ui = start(host, ...rest), receive = ui.receive;
        let key: {queueId:string;version:number;itemId:string;revision:number};
        Reflect.set(window, 'oldAction', (type:string) => host.postMessage({type, ...key, action:'remove'}));
        ui.receive = (m:any) => {
          if (m.type === 'queue/snapshot' && m.snapshot.items.length) {
            const {queueId, version, items} = m.snapshot;
            key = {queueId, version, itemId:items[0].itemId, revision:items[0].revision};
          }
          return receive(m);
        };
        return ui;
      }});
    }});
  });
  const ui = await desktopQueue(page, saved ? 'draft' : true, {language,contextGeneration:4});
  const {chat, input, action} = ui;
  const original = await page.locator('iframe').elementHandle();
  await page.evaluate(({pause,mode}) => {
    const api=Reflect.get(window,'__TAURI_INTERNALS__'),invoke=api.invoke.bind(api);
    const count={submits:0,retries:0,queries:0,changes:0,watches:0,stale:0,late:0,action:'',
      valid:mode!=='read',fail:mode!=='receipt' && mode!=='same',reads:0,rotate:false};
    Reflect.set(window,'flowProbe',count);
    const exhausted=pause==='noProgress', planning=mode==='planning';
    const itemId=crypto.randomUUID(), oldId=crypto.randomUUID(), newId=crypto.randomUUID();
    const stepId=planning?null:'original-step', revision=planning?2:exhausted?6:4;
    const version=planning?5:exhausted?18:12;
    const plan={title:'Long workflow title · '.repeat(12),summary:'summary',tasks:[
      {id:stepId,title:'Check the pending step · '.repeat(7),description:'',status:'pending'},
      {id:'next-step',title:'Next',description:'',status:'pending'}]};
    let receipt:any;
    function state(){
      const {projectId,chatArea,queueId}=receipt;
      const generation=receipt.generation+count.retries, failed=count.fail && !count.retries;
      const active=count.action==='resumeFlow';
      return {projectId,chatArea,conversationId:queueId,generation,contextGeneration:4,cwd:'/fixture',pid:failed?null:23,
        status:failed?'failed':active?'running':'idle',failure:failed?'exited':null,executionReady:!failed,
        execution: active?{projectId,chatArea,generation,executionId:newId}:undefined,
        queueVersion:version+(count.rotate?1:0)+(active?2:count.action?1:0)};
    }
    function invalid():never { count.stale++; throw 'STALE'; }
    api.invoke=async(cmd:string,args:any)=>{
      if(cmd==='submit_execution'){
        const {projectId,chatArea,queueId,generation,submissionId,draftRevision,workflow,attachments}=args.input;
        if(++count.submits!==1 || !workflow || attachments.length || chatArea!=='main')return invalid();
        receipt={projectId,chatArea,queueId,generation,submissionId,draftRevision,itemId,version:2,kind:'saved',execution:null};
        if(mode==='late' || mode==='bound'){
          await new Promise<void>(release=>Reflect.set(window,'releaseOld',release));
          count.late++;
          return {...receipt,execution:{projectId,chatArea,generation,executionId:oldId}};
        }
        if(mode==='receipt')return receipt;
        // Wait for the failed generation to reach the bridge before reporting
        // the lost submit reply. This prevents a lookup on the still-live poll.
        if(mode!=='same')await new Promise<void>(release=>Reflect.set(window,'lostSubmit',release));
        throw 'DURABILITY_UNCERTAIN';
      }
      if(!receipt)return invoke(cmd,args);
      const s=state();
      if(cmd==='runtime_states')return [s];
      if(cmd==='retry_runtime'){
        if(!s.failure || args.generation!==s.generation || args.projectId!==s.projectId || args.chatArea!==s.chatArea)return invalid();
        count.retries++;return state();
      }
      if(cmd==='load_area' && args.chatArea==='main'){
        count.reads++;
        const v=await invoke(cmd,args);
        const row={itemId,state:s.execution?'running':'waiting',revision:revision+Number(!!s.execution),sequence:1,
          text:'@llsccai-task '+ 'local-fixture-'.repeat(20),attachments:[],taskFlow:true,flowDone:0,
          plan:planning?undefined:plan,flowStatus:{stepId,requiresReview:false,reason:s.execution?'ready':exhausted?'exhausted':'hold',
            retriesUsed:planning?0:exhausted?(s.execution?0:3):1},
          ...(s.execution?{executionId:newId}:{})};
        return {...v,queuePending:false,queue:{queueId:receipt.queueId,version:s.queueVersion,
          paused:count.action?null:pause,items:count.action==='clearFlow'?[]:[row]}};
      }
      if(cmd==='watch_execution'){
        count.watches++;
        if(!s.execution || args.execution?.executionId!==newId || args.execution.generation!==s.generation)return invalid();
        return;
      }
      if(cmd!=='lookup_submission' && cmd!=='change_queue')return invoke(cmd,args);
      const t=args.target;
      if(t.projectId!==s.projectId || t.chatArea!==s.chatArea || t.generation!==s.generation || t.queueId!==receipt.queueId)return invalid();
      if(cmd==='lookup_submission'){
        if(args.submissionId!==receipt.submissionId)return invalid();
        count.queries++;
        if(s.failure || !count.valid)throw 'READ_FAILED';
        if(mode==='remount' && count.queries===2){
          await new Promise<void>(release=>Reflect.set(window,'releaseRead',release));
        }
        return {...receipt,observedVersion:s.queueVersion,execution:s.execution??null,
          disposition:s.execution?'active':count.action?'cleared':'waiting'};
      }
      count.changes++;
      const c=args.change;
      if(!count.retries || s.failure || !count.valid || count.action || c.version!==s.queueVersion || c.itemId!==itemId ||
        c.revision!==revision || !(c.action==='clearFlow'||c.action==='resumeFlow'&&c.stepId===stepId))return invalid();
      count.action=c.action;
    };
  },{pause,mode});
  const stats=()=>page.evaluate(()=>Reflect.get(window,'flowProbe'));
  const button=(name:string)=>chat.locator(`[data-role=task-restore-${name}]`);
  const dialog=chat.locator('[data-role=task-restore]');
  const held=chat.locator('[data-submission-pending]'), send=chat.locator('[data-role=send]');
  const retry=page.locator('.area-row .retry');
  const text='@llsccai-task fixture', draft=saved?text:'new draft\nkeep this line';
  await input.fill(text);await input.press('Enter');
  await expect.poll(stats).toMatchObject({submits:1});
  if(mode!=='receipt' && mode!=='same'){
    await expect(retry).toBeVisible();
    await expect(chat.locator('[data-cli-input]')).toHaveCount(0);
    if(mode==='bound')await page.evaluate(()=>Reflect.get(window,'releaseOld')());
    else if(mode==='late')await page.clock.fastForward(8001);
    else await page.evaluate(()=>Reflect.get(window,'lostSubmit')());
    await expect(held).toHaveCount(1);
    await expect(send).toBeDisabled();
    if(!saved)await input.fill(draft);
    else await expect(input).not.toBeEditable();
    await expect(action('pause')).toHaveCount(0);
    await retry.hover();await retry.click();
    await expect.poll(stats).toMatchObject({retries:1,queries:1,changes:0,watches:0});
  }
  const sameFrame=async()=>expect(await original?.evaluate(el=>el.isConnected)).toBe(true);
  return {...ui,stats,button,dialog,held,sendButton:send,draft,sameFrame,original};
}

for(const pause of ['stopped','noProgress'] as const) {
  for(const choice of ['clear','continue'] as const) {
    test(`Z43 ${pause} original window ${choice}`,async({page})=>{
      const {action,stats,input,chat,button,dialog,sendButton,draft,sameFrame,held,errors}=await scenario(page,pause);
      const manage=action('pause');
      await expect(held).toHaveCount(1);await expect(input).toHaveValue(draft);
      await expect(chat.locator('[data-role=flow-status]')).toContainText(pause==='stopped'?'1/3':'3 次');
      await expect(chat.locator('[data-role=flow-countdown]')).toHaveCount(0);
      await expect(action('remove')).toHaveCount(0);await expect(action('begin')).toHaveCount(0);
      await expect(manage).toBeVisible();await expect(action('reconnect')).toHaveCount(0);
      // A queued generic action from the previous renderer must not reach IPC.
      await input.evaluate(()=>{
        const request=Reflect.get(window,'oldAction');
        request('queue/resume');request('queue/edit');request('queue/pause');
      });
      await manage.hover();await manage.press('Enter');
      await expect(dialog).toBeVisible();await expect(button('clear')).toBeEnabled();await expect(button('continue')).toBeEnabled();
      await button('dismiss').click();await expect(dialog).not.toBeVisible();
      expect(await stats()).toMatchObject({submits:1,queries:1,changes:0,watches:0,stale:0});
      await expect(sendButton).toBeDisabled();await expect(input).toHaveValue(draft);
      await manage.click();await button(choice).press('Enter');
      await expect(held).toHaveCount(0);await expect(input).toHaveValue(draft);
      await expect.poll(stats).toMatchObject({submits:1,retries:1,queries:2,changes:1,watches:choice==='continue'?1:0,
        action:choice==='continue'?'resumeFlow':'clearFlow',stale:0});
      await expect(sendButton).toBeEnabled();await sameFrame();expect(errors).toEqual([]);
    });
  }

  test(`Z43 ${pause} manual reread only restores the menu`,async({page})=>{
    const {action,input,stats,held,sendButton,button,draft,sameFrame}=await scenario(page,pause,'read','zh-cn',true);
    await expect(action('reconnect')).toHaveText('重新读取');await expect(action('pause')).toHaveCount(0);
    await page.evaluate(()=>{Reflect.get(window,'flowProbe').valid=true;});
    await action('reconnect').hover();await action('reconnect').press('Enter');
    await expect(action('pause')).toBeVisible();await expect(held).toHaveCount(1);
    await expect(input).toHaveValue(draft);await expect(sendButton).toBeDisabled();
    expect(await stats()).toMatchObject({submits:1,queries:2,changes:0,watches:0,stale:0});
    await action('pause').click();await button('clear').click();
    await expect(held).toHaveCount(0);await expect(input).toHaveValue(draft);await expect(sendButton).toBeEnabled();
    expect(await stats()).toMatchObject({submits:1,queries:3,changes:1,action:'clearFlow',watches:0,stale:0});
    await sameFrame();
  });

  test(`Z43 ${pause} late old receipt leaves the newer draft intact`,async({page})=>{
    const {action,input,stats,held,button,draft,sameFrame,sendButton,errors}=await scenario(page,pause,'late');
    await action('pause').click();await expect(button('continue')).toBeEnabled();
    await page.evaluate(()=>Reflect.get(window,'releaseOld')());
    await expect.poll(stats).toMatchObject({submits:1,late:1,changes:0,queries:1,watches:0});
    await expect(held).toHaveCount(1);await expect(input).toHaveValue(draft);await expect(sendButton).toBeDisabled();
    await button('continue').click();await expect(held).toHaveCount(0);
    await expect.poll(stats).toMatchObject({submits:1,retries:1,queries:2,changes:1,action:'resumeFlow',watches:1,stale:0});
    await expect(input).toHaveValue(draft);await sameFrame();expect(errors).toEqual([]);
  });
}

for(const mode of ['same','receipt'] as const)test(`Z43 ${mode} resolves before replacement without a held action`,async({page})=>{
  const {input,action,stats,button,held,sameFrame}=await scenario(page,'stopped',mode);
  await expect(input).toHaveValue('');await expect(held).toHaveCount(0);
  await page.evaluate(()=>{Reflect.get(window,'flowProbe').fail=true;});
  await page.locator('.area-row .retry').click();await expect(action('pause')).toBeVisible();
  await action('pause').click();await button('continue').click();
  await expect(input).toHaveValue(/taskId: "original-step"/);
  expect(await stats()).toMatchObject({submits:1,retries:1,queries:mode==='receipt'?0:1,changes:0,watches:0,stale:0});
  await sameFrame();
});

test('Z43 bound old execution needs its own disposition',async({page})=>{
  const {input,chat,stats,action,button,held,draft}=await scenario(page,'noProgress','bound');
  await expect(action('reconnect')).toBeVisible();await expect(action('pause')).toHaveCount(0);
  await chat.locator('[data-i18n=ccTaskFlow]').click();
  await expect(button('continue')).toBeDisabled();await expect(button('clear')).toBeDisabled();
  await button('dismiss').click();await action('reconnect').click();
  await expect.poll(stats).toMatchObject({submits:1,late:1,queries:2,changes:0,watches:0,stale:0});
  await expect(held).toHaveCount(1);await expect(input).toHaveValue(draft);await expect(action('pause')).toHaveCount(0);
});

test('Z43 planning stop resumes with a null step ID',async({page})=>{
  const {action,button,held,stats,input,draft}=await scenario(page,'stopped','planning');
  await action('pause').click();await button('continue').click();await expect(held).toHaveCount(0);
  await expect.poll(stats).toMatchObject({submits:1,retries:1,queries:2,changes:1,action:'resumeFlow',watches:1,stale:0});
  await expect(input).toHaveValue(draft);
});

test('Z43 remount rechecks the same pending send before enabling the returned document',async({page})=>{
  const {input,action,button,held,stats,draft,original}=await scenario(page,'noProgress','remount');
  await expect(action('pause')).toBeVisible();
  await page.locator('[data-area=parallel]').click();await expect(input).toHaveValue('');await expect(held).toHaveCount(0);
  await page.locator('[data-area=main]').click();await expect(input).toHaveValue(draft);
  await page.waitForFunction(()=>!!Reflect.get(window,'releaseRead'));
  await expect(action('pause')).toHaveCount(0);await expect(held).toHaveCount(1);
  await page.evaluate(()=>Reflect.get(window,'releaseRead')());await action('pause').click();await button('clear').click();
  await expect(held).toHaveCount(0);await expect(input).toHaveValue(draft);
  expect(await original?.evaluate(el=>el.isConnected)).toBe(false);
  expect(await stats()).toMatchObject({submits:1,retries:1,queries:3,changes:1,action:'clearFlow',watches:0,stale:0});
});

test('Z43 an open menu cannot act after a newer queue revision',async({page})=>{
  const {input,draft,action,button,stats,held}=await scenario(page,'noProgress','stale');
  await action('pause').click();await expect(button('continue')).toBeEnabled();
  await page.evaluate(()=>{Reflect.get(window,'flowProbe').rotate=true;});
  await expect.poll(stats).toMatchObject({queries:2});
  await button('continue').press('Enter');await expect(held).toHaveCount(1);
  await expect(input).toHaveValue(draft);await expect(action('pause')).toBeVisible();
  expect(await stats()).toMatchObject({submits:1,changes:0,watches:0,stale:0});
});

for(const language of Object.keys(languages))test(`Z43 paused workflow layout ${language}`,async({page},info)=>{
  const {queue,chat,input,draft,action,button,dialog,stats,errors,sameFrame}=await scenario(page,'noProgress','retry',language);
  const trigger=action('pause'),row=queue.locator('li[data-state=waiting]');
  const panel=chat.locator('[data-role=task-flow-todo-panel]');
  await expect(trigger).toBeVisible();await action('toggle').click();await expect(row).toBeHidden();await action('toggle').click();
  await panel.locator('button').first().click();await expect(panel.locator('button').first()).toHaveAttribute('aria-expanded','true');
  await panel.locator('button').first().click();
  for(const width of [760,320])for(const theme of ['light','dark'] as const){
    await page.setViewportSize({width:width===320?320:1310,height:880});await page.emulateMedia({colorScheme:theme});
    await expect(chat.locator('html')).toHaveAttribute('lang',language);
    await expect(chat.locator('html')).toHaveAttribute('data-theme',theme);
    await expect.poll(()=>chat.locator('[data-chat-view]').evaluate(el=>el.clientWidth)).toBe(width);
    await row.hover();await trigger.hover();await expect(trigger).toBeInViewport({ratio:1});
    expect(await row.evaluate(el=>{const s=getComputedStyle(el);return [s.fontSize,s.borderTopWidth,s.paddingTop,s.alignItems];}))
      .toEqual(['12px','0px','0px','flex-start']);
    const capture=language==='de'&&theme==='light'&&width===320 || language==='zh-cn'&&theme==='dark'&&width===760;
    if(capture)await page.screenshot({path:info.outputPath(`paused-${width}.png`)});
    await trigger.focus();await trigger.press('Enter');await expect(dialog).toBeVisible();
    await expect(button('progress')).toHaveText('0/2');
    for(const name of ['dismiss','clear','continue']){
      const b=button(name);await b.hover();await expect(b).toBeEnabled();await expect(b).toBeInViewport({ratio:1});
      await expect(b).toHaveAccessibleName(/.+/);
    }
    expect(await chat.locator('html,[data-chat-view],.task-queue,.task-queue__bar,.task-queue li,[data-role=task-flow-todo-panel],.task-restore[open],.task-restore__body,.task-restore__desc,.task-restore__footer')
      .evaluateAll(els=>Math.max(...els.map(e=>e.scrollWidth-e.clientWidth)))).toBeLessThanOrEqual(1);
    expect(await button('name').evaluate(el=>el.scrollWidth>el.clientWidth&&getComputedStyle(el).textOverflow==='ellipsis')).toBe(true);
    const metrics=await dialog.evaluate(el=>{
      const css=(selector:string)=>getComputedStyle(el.querySelector(selector)!);
      const button=css('.task-restore__btn'),body=css('.task-restore__body');
      return [getComputedStyle(el).borderTopWidth,button.height,button.borderTopWidth,css('.task-restore__footer').justifyContent,
        button.fontSize,button.paddingLeft,body.paddingLeft,body.gap];
    });
    expect(metrics.slice(0,4)).toEqual(['1px','30px','1px','flex-end']);
    if(capture){
      console.log(`Z43 ${width} metrics ${metrics.join(' ')}`);
      await dialog.screenshot({path:info.outputPath(`restore-${width}.png`)});
    }
    await button('dismiss').press('Enter');await expect(trigger).toBeFocused();await expect(input).toHaveValue(draft);
  }
  expect(await stats()).toMatchObject({submits:1,queries:1,changes:0,watches:0,stale:0});
  await sameFrame();expect(errors).toEqual([]);
});
