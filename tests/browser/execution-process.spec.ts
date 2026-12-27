import { test, expect, type Page } from '@playwright/test';
import { languages } from '../../src/i18n/index.ts';
import { riverPng } from './riverPng';
import { desktop } from './executionDesktop';

async function burst(page:Page,engine:string,language='zh-cn',width=570,theme:'light'|'dark'='dark'){
  // Observe the real renderer boundary, never stringify prompts or images to the log.
  await page.addInitScript(()=>{
    if(window===top)return;
    const stats={bytes:0,patches:0,render:0,clock:0,tools:0,final:false};
    Object.assign(window,{stats});
    Object.defineProperty(window,'startChat',{configurable:true,set(start){
      Object.defineProperty(window,'startChat',{value:(...args:unknown[])=>{
        const renderer=start(...args), receive=renderer.receive;
        renderer.receive=(m:any)=>{
          if(m.type!=='message/patch')return receive(m);
          stats.bytes+=new TextEncoder().encode(JSON.stringify(m)).length;stats.patches++;
          Object.assign(stats,{chars:m.segments.filter((s:any)=>s.kind==='text' && s.text==='增'.repeat(1000)).length*1000,
            complete:m.segments.filter((s:any)=>s.kind==='tool' && s.tool?.status==='success').length});
          stats.tools=m.segments.filter((s:any)=>s.kind==='tool').length;
          stats.final=m.segments.some((s:any)=>s.final && s.text==='终态');
          const t=performance.now();receive(m);stats.render+=performance.now()-t;
        };return renderer;
      }});
    }});
  });
  const {chat,submit,errors,input}=await desktop(page,language);
  await page.setViewportSize({width:width===320?320:width+550,height:850});await page.emulateMedia({colorScheme:theme});
  const html=chat.locator('html');await expect(html).toHaveAttribute('lang',language);await expect(html).toHaveAttribute('data-theme',theme);
  await expect.poll(()=>chat.locator('[data-chat-view]').evaluate(el=>el.clientWidth)).toBe(width);
  await page.evaluate(()=>{Object.assign(Reflect.get(window,'probe'),{structured:true,stress:true});});
  await submit();await expect(chat.locator('.task-queue li')).toHaveCount(55);
  await input.fill('保留草稿');await input.evaluate((el:HTMLTextAreaElement)=>{el.setSelectionRange(1,3);el.dispatchEvent(new CompositionEvent('compositionstart',{bubbles:true}));});
  const stats=await page.evaluate(async()=>{
    const p=Reflect.get(window,'probe'), win=document.querySelector('iframe')!.contentWindow!, metrics=Reflect.get(win,'stats');
    const q=win.document.querySelector('.task-queue')!, row=q.querySelector('li');
    const observer=new MutationObserver(records=>{for(const r of records)if((r.target as Element).nodeName==='TIME'||Array.from(r.addedNodes).some(n=>n.nodeName==='TIME'))metrics.clock++;});
    observer.observe(q,{childList:true,subtree:true});
    const before=p.loads, writes=p.calls.length, version=p.version(), users=p.calls.filter((c:any)=>c.command==='submit_execution').length;
    const overflow=Math.max(...[q,q.querySelector('ol')!,win.document.querySelector('[data-chat-view]')!].map(e=>e.scrollWidth-e.clientWidth));
    const start=performance.now();
    for(let i=0;i<1000;i++){
      p.push({type:'text',segment:0,delta:'增',sample:i+1});
      if(i%20===0){const id='tool-'+i,segment=i/20+1;p.push({type:'tool',id,segment,name:'Read'});p.push({type:'toolResult',id,segment,content:'ok',failed:false});}
    }
    await new Promise<void>(resolve=>requestAnimationFrame(()=>requestAnimationFrame(()=>resolve())));
    const wall=Math.round(performance.now()-start),stable=row===q.querySelector('li'),time=q.querySelector('time')?.textContent;
    const loads=p.loads-before, commands=p.calls.length-writes, versions=p.version()-version,
      submits=p.calls.filter((c:any)=>c.command==='submit_execution').length-users;
    observer.disconnect();
    metrics.pre={chars:metrics.chars,complete:metrics.complete,tools:metrics.tools,patches:metrics.patches,final:metrics.final};
    p.push({type:'text',segment:51,delta:'终态'});p.push({type:'finalParts',segments:[51]});p.push({type:'taskState',phase:'succeeded'});p.push({type:'terminal',outcome:'succeeded'});
    return {...metrics,render:Math.round(metrics.render),wall,loads,commands,versions,submits,stable,time,overflow};
  });
  console.log('BURST',engine,JSON.stringify({...stats,width,theme,language}));
  expect(stats.pre).toMatchObject({chars:1000,complete:50,tools:50,final:false});
  expect(stats.pre.patches).toBeGreaterThan(0);
  expect(stats).toMatchObject({loads:0,commands:0,versions:0,submits:0,stable:true,tools:50,final:true});
  expect(stats.overflow).toBeLessThanOrEqual(1);
  await expect(input).toHaveValue('保留草稿');await expect(input).toBeFocused();
  expect(await input.evaluate((el:HTMLTextAreaElement)=>{el.dispatchEvent(new CompositionEvent('compositionend',{bubbles:true}));return [el.selectionStart,el.selectionEnd];})).toEqual([1,3]);
  expect(stats.time).toMatch(/^\d\d:\d\d:\d\d$/);expect(stats.clock).toBeLessThanOrEqual(1);
  expect(stats.patches).toBeLessThanOrEqual(3);expect(stats.bytes).toBeLessThan(100000);
  const reply=chat.locator('[data-id^=cli-reply-]');await expect(reply).toContainText('终态');
  const toggle=reply.locator('.task-process__toggle');await expect(toggle).toHaveAccessibleName(/.+/);await toggle.hover();
  await toggle.press('Space');await expect(toggle).toHaveAttribute('aria-expanded','true');await expect(reply).toContainText('增'.repeat(1000));
  await toggle.press('Enter');await expect(toggle).toHaveAttribute('aria-expanded','false');await expect(toggle).toBeFocused();expect(errors).toEqual([]);
}

test('burst: 1000 deltas, 50 tools, 55 queue rows and terminal before next frame',async({page},info)=>burst(page,info.project.name));

for (const language of Object.keys(languages)) test(`Z19 performance and interaction matrix ${language}`,async({context},info)=>{
  test.setTimeout(80000);
  for(const width of [320,760])for(const theme of ['light','dark'] as const){
    const page=await context.newPage();
    await burst(page,info.project.name,language,width,theme);
    await page.close();
  }
});

test('task process: one disclosure, stable manual choice, committed answer, search and copy', async ({page},info)=>{
  const {chat,submit,push,calls,errors}=await desktop(page);
  await page.evaluate(()=>Reflect.get(window,'probe').structured=true);
  await submit();
  const reply=chat.locator('[data-id^="cli-reply-"]'), toggle=reply.locator('.task-process__toggle');
  const owner=await page.evaluate(()=>Reflect.get(window,'probe').owner.executionId);
  await push({type:'request',modelRequestId:'req1',request:{executionId:owner,modelRequestId:'req1',ordinal:0,origin:'main',state:'open',usageRevision:0}});
  await push({type:'text',segment:0,modelRequestId:'req1',delta:'进度内容可搜索'});
  for (let i=1;i<=3;i++) {
    await push({type:'tool',segment:i,id:`cmd-${i}`,name:'Bash',input:{command:'echo ok'},modelRequestId:'req1'});
    await push({type:'toolResult',segment:i,id:`cmd-${i}`,failed:i===2,content:'local output',modelRequestId:'req1'});
  }
  await expect(toggle).toHaveAttribute('aria-expanded','true');
  await expect(reply.locator('.task-tools__toggle')).toContainText('1 条失败');
  await reply.locator('.task-tools__toggle').click();
  await expect(reply.locator('.task-tools__body [data-tool-status=failed]')).toHaveCount(1);
  await expect(reply).not.toContainText(/echo ok|local output/);
  const progress = reply.getByText('进度内容可搜索',{exact:true});
  await progress.evaluate(el=>{
    const node=el.firstChild!;
    const range=el.ownerDocument.createRange();
    range.setStart(node,0); range.setEnd(node,4);
    const selection=el.ownerDocument.getSelection()!;
    selection.removeAllRanges(); selection.addRange(range);
    el.dispatchEvent(new Event('copy',{bubbles:true,cancelable:true}));
  });
  await expect.poll(()=>page.evaluate(()=>Reflect.get(window,'probe').copied)).toBe('进度内容');
  await push({type:'text',segment:4,delta:'仍在处理'});
  expect(await progress.evaluate(el=>el.ownerDocument.getSelection()?.toString())).toBe('进度内容');
  await progress.evaluate(el=>el.ownerDocument.getSelection()?.removeAllRanges());
  await expect(reply).toContainText('仍在处理');
  await toggle.click();
  await push({type:'text',segment:5,delta:'最终答案'});
  await expect(toggle).toHaveAttribute('aria-expanded','false');
  await toggle.click(); await toggle.hover();
  if(info.project.name==='chromium')await page.screenshot({path:info.outputPath('process-open.png')});
  await push({type:'finalParts',segments:[5]});
  await push({type:'taskState',phase:'succeeded',elapsedMs:73000});
  await push({type:'terminal',outcome:'succeeded'});
  await expect(toggle).toHaveAttribute('aria-expanded','false');
  await expect(toggle).toContainText('1 分 13 秒');
  await expect(reply.getByText('最终答案',{exact:true})).toBeVisible();
  await expect(reply.getByText('进度内容可搜索',{exact:true})).toBeHidden();
  await reply.locator('.task-final-copy').click();
  await expect.poll(()=>page.evaluate(()=>Reflect.get(window,'probe').copied)).toBe('最终答案');
  await page.getByRole('button',{name:'聊天菜单'}).click();
  await page.getByRole('button',{name:'搜索记录'}).click();
  const field=page.getByRole('textbox',{name:'搜索记录'}); await field.fill('进度内容可搜索');
  await expect(reply.getByText('进度内容可搜索',{exact:true})).toBeVisible();
  await field.press('Escape'); await expect(toggle).toHaveAttribute('aria-expanded','false');
  await page.setViewportSize({width:320,height:740}); await page.emulateMedia({colorScheme:'light'});
  if(info.project.name==='chromium') await page.screenshot({path:info.outputPath('process-final.png')});
  await toggle.click();await expect(toggle).toHaveAttribute('aria-expanded','true');
  expect(await reply.evaluate(el=>el.scrollWidth-el.clientWidth)).toBeLessThanOrEqual(1);
  await page.setViewportSize({width:1120,height:740});
  await page.locator('[data-area=parallel]').click();await expect(reply).toHaveCount(0);
  await page.locator('[data-area=main]').click();await expect(toggle).toHaveAttribute('aria-expanded','true');
  await expect(reply.getByText('最终答案',{exact:true})).toHaveCount(1);
  expect((await calls()).map(c=>c.command)).toEqual(['submit_execution','watch_execution']);
  expect(errors).toEqual([]);
});

for (const result of ['succeeded','cancelled','failed','unknown'] as const) test(`Z09 lost watch then durable ${result}`,async({page})=>{
  const {chat,input,send,calls,errors,push}=await desktop(page);
  await page.evaluate(()=>Object.assign(Reflect.get(window,'probe'),{structured:true,loss:true,misses:20}));
  await input.fill('测试任务'); await send.click();
  await expect.poll(()=>page.evaluate(()=>Reflect.get(window,'probe').observed)).toBe(true);
  const executionId=await page.evaluate(()=>Reflect.get(window,'probe').owner.executionId);
  await push({type:'request',modelRequestId:'only',request:{executionId,modelRequestId:'only',ordinal:0,origin:'main',state:'completed',usageRevision:0}});
  await push({type:'text',segment:0,modelRequestId:'only',delta:'保存的回复'});
  if(result==='succeeded')await push({type:'finalParts',segments:[0]});
  await push({type:'taskState',phase:result==='unknown'?'review':result});
  await push({type:'terminal',outcome:result});
  const reply=chat.locator('[data-role=assistant]');
  await expect(reply).toHaveAttribute('data-task-phase',result==='unknown'?'review':result);
  await expect(reply).toHaveCount(1);
  await expect(reply.locator('[data-final-part]')).toHaveCount(result==='succeeded'?1:0);
  if(result==='unknown') {
    await expect(chat.locator('[data-queue-action=hold]')).toBeVisible();
    await expect(chat.locator('[data-cli-input]')).toHaveCount(0);
  } else await expect(chat.locator('[data-cli-input]')).toHaveCount(1);
  expect((await calls()).filter(c=>c.command!=='watch_execution').map(c=>c.command)).toEqual(['submit_execution']);
  if(result==='succeeded') {
    await input.fill('明确的新任务'); await send.click();
    await expect.poll(async()=> (await calls()).filter(c=>c.command==='submit_execution').map(c=>c.args.input.text)).toEqual(['测试任务','明确的新任务']);
  }
  expect(errors).toEqual([]);
});

test('Z09 bounded observation, stale packets, draft and explicit reconnect',async({page},info)=>{
  const {chat,input,send,calls,push,errors}=await desktop(page);
  await page.evaluate(()=>Object.assign(Reflect.get(window,'probe'),{structured:true,loss:true,misses:4,partial:true}));
  await input.fill('测试任务'); await send.click();
  const again=chat.locator('[data-queue-action=reconnect]');
  await expect(again).toBeVisible({timeout:8000});
  await expect(again).toHaveAccessibleName('重新连接');
  await expect(chat.locator('[data-state=running]')).toHaveCount(1);
  await expect(chat.locator('[data-role=assistant]')).toHaveAttribute('data-task-phase','running');
  expect((await calls()).filter(c=>c.command==='watch_execution')).toHaveLength(4);
  await page.evaluate(()=>Reflect.get(window,'probe').late());
  await expect(chat.locator('[data-role=messages]')).not.toContainText('旧通道');
  for(const width of [320,760]) {
    await page.setViewportSize({width:width===320?320:1310,height:790});await page.emulateMedia({colorScheme:width===320?'light':'dark'});
    await again.hover();await again.focus();
    const size=await chat.locator('[data-chat-view]').evaluate(e=>[e.clientWidth,e.scrollWidth-e.clientWidth]);
    if (info.project.name==='chromium') await page.screenshot({path:info.outputPath(`reconnect-${width}.png`)});
    console.log('Z09 reconnect',info.project.name,size);expect(size).toEqual([width,0]);
  }
  await again.press('Enter');
  await expect.poll(async()=> (await calls()).filter(c=>c.command==='watch_execution').length).toBe(5);
  await expect(again).toHaveCount(0); await expect(input).toBeEditable();
  await input.fill('正在编辑的草稿');
  await push({type:'text',segment:0,delta:'后缀'});
  await expect(chat.locator('[data-role=assistant]')).toContainText('前缀后缀');
  await expect(chat.locator('[data-role=assistant]')).not.toContainText('前缀前缀');
  await expect(input).toHaveValue('正在编辑的草稿');
  await page.locator('[data-area=parallel]').click();
  await page.evaluate(()=>Reflect.get(window,'probe').late());
  await expect(chat.locator('[data-role=assistant]')).toHaveCount(0);
  expect((await calls()).filter(c=>['submit_execution','stop_execution','answer_execution','change_queue'].includes(c.command))).toHaveLength(1);
  expect(errors).toEqual([]);
});

test('Z09 dropped terminal without watch rejection still reconciles the committed result',async({page})=>{
  const {input,chat,submit,push,calls,errors}=await desktop(page);
  await page.evaluate(()=>{Object.assign(Reflect.get(window,'probe'),{structured:true,loss:true,misses:0});});
  await submit();await input.fill('保留本地草稿');
  const executionId=await page.evaluate(()=>Reflect.get(window,'probe').current().executionId);
  await push({type:'request',modelRequestId:'r',request:{executionId,modelRequestId:'r',ordinal:0,origin:'main',state:'completed',usageRevision:0}});
  await push({type:'text',segment:0,modelRequestId:'r',delta:'已提交'});
  await page.evaluate(()=>Reflect.get(window,'probe').detach());
  await push({type:'finalParts',segments:[0]});await push({type:'taskState',phase:'succeeded'});await push({type:'terminal',outcome:'succeeded'});
  await expect(chat.locator('[data-final-part]')).toHaveText('已提交');
  await expect(chat.locator('[data-cli-input]')).toHaveCount(1);
  await expect(input).toHaveValue('保留本地草稿');
  expect((await calls()).map(c=>c.command)).toEqual(['submit_execution','watch_execution']);expect(errors).toEqual([]);
});

test('Z09 first maintenance defers the actual user row until payload dispatch',async({page})=>{
  const {chat,submit,push,calls,errors}=await desktop(page);
  await page.evaluate(()=>{Object.assign(Reflect.get(window,'probe'),{structured:true,maintenance:true});});
  await submit();
  const rows=chat.locator('[data-role=messages]'),user=rows.locator('[data-role=user]');
  await expect(user).toHaveCount(0);
  await push({type:'compacted',before:900,after:300});
  await push({type:'taskState',phase:'betweenSteps'});await push({type:'terminal',outcome:'succeeded'});
  await expect.poll(async()=> (await calls()).filter(c=>c.command==='watch_execution').length).toBe(2);
  await expect(user).toContainText('编辑后 B');await expect(user).toContainText('new.png');
  const executionId=await page.evaluate(()=>Reflect.get(window,'probe').current().executionId);
  await push({type:'request',modelRequestId:'r',request:{executionId,modelRequestId:'r',ordinal:0,origin:'main',state:'completed',usageRevision:0}});
  await push({type:'text',segment:0,modelRequestId:'r',delta:'完成 B'});await push({type:'finalParts',segments:[0]});
  await push({type:'taskState',phase:'succeeded'});await push({type:'terminal',outcome:'succeeded'});
  for(const remount of [false,true]) {
    if(remount){await page.locator('[data-area=parallel]').click();await expect(user).toHaveCount(0);await page.locator('[data-area=main]').click();}
    await expect(rows.locator('[data-final-part]')).toHaveText('完成 B');await expect(user).toHaveCount(1);
    await expect(user).toContainText('编辑后 B');await expect(user).toContainText('new.png');
    await expect(rows).not.toContainText(/未发送 A|old.png|\/compact/);
    expect(await rows.locator('[data-role=user],[data-role=assistant]').evaluateAll(els=>els.map(e=>e.getAttribute('data-role')))).toEqual(['user','assistant']);
  }
  expect((await calls()).filter(c=>c.command==='submit_execution')).toHaveLength(1);expect(errors).toEqual([]);
});

test('Z09 missed checkpoint follows only the new permission without auto-answers',async({page})=>{
  const {input,send,chat,calls,push,errors}=await desktop(page);
  await page.evaluate(()=>{Object.assign(Reflect.get(window,'probe'),{structured:true,loss:true,misses:1});});
  await input.fill('测试任务');await send.click();
  await expect.poll(()=>page.evaluate(()=>Reflect.get(window,'probe').observed)).toBe(true);
  await push({type:'taskState',phase:'betweenSteps'});await push({type:'terminal',outcome:'succeeded'});
  await expect.poll(async()=> (await calls()).filter(c=>c.command==='watch_execution').at(-1)?.args.execution.executionId).toBe(await page.evaluate(()=>Reflect.get(window,'probe').current().executionId));
  await page.evaluate(()=>Reflect.get(window,'probe').late());
  await push({type:'permission',requestId:'new',name:'Read',input:{path:'新步骤'}});
  const dialog=chat.locator('.ask-modal');await expect(dialog).toContainText('新步骤');
  await expect(chat.locator('[data-role=messages]')).not.toContainText('旧通道');
  expect((await calls()).filter(c=>c.command==='answer_execution')).toHaveLength(0);
  await dialog.getByText('拒绝',{exact:true}).click();await dialog.locator('.ask-modal__btn--primary').click();
  await expect.poll(async()=> (await calls()).filter(c=>c.command==='answer_execution').map(c=>c.args.requestId)).toEqual(['new']);
  expect((await calls()).filter(c=>c.command==='submit_execution')).toHaveLength(1);expect(errors).toEqual([]);
});

test('Z09 generation change rejects the obsolete channel and keeps the draft',async({page})=>{
  const {input,chat,calls,push,submit,errors}=await desktop(page);
  await page.evaluate(()=>{Object.assign(Reflect.get(window,'probe'),{structured:true,loss:true,misses:0});});
  await submit();await input.fill('新草稿');await page.evaluate(()=>Reflect.get(window,'probe').rotate());
  await expect.poll(async()=> (await calls()).filter(c=>c.command==='watch_execution').at(-1)?.args.execution.generation).toBe(4);
  await page.evaluate(()=>Reflect.get(window,'probe').late());
  await push({type:'text',segment:0,delta:'新代输出'});await expect(chat.locator('[data-role=messages]')).toContainText('新代输出');
  await expect(chat.locator('.ask-modal')).toHaveCount(0);await expect(input).toHaveValue('新草稿');
  expect((await calls()).filter(c=>c.command!=='watch_execution')).toHaveLength(1);expect(errors).toEqual([]);
});

test('Z09 process failure does not inherit a transport unlock',async({page})=>{
  const {chat,input,send,calls,errors,push}=await desktop(page);
  await page.evaluate(()=>{Object.assign(Reflect.get(window,'probe'),{structured:true,loss:true,misses:20});});
  await input.fill('测试任务');await send.click();
  await expect.poll(()=>page.evaluate(()=>Reflect.get(window,'probe').observed)).toBe(true);
  await page.evaluate(()=>{Reflect.get(window,'probe').failed=true;});
  await expect(chat.locator('[data-queue-action=reconnect]')).toBeVisible({timeout:8000});
  await push({type:'taskState',phase:'failed'});await push({type:'terminal',outcome:'failed'});
  await expect(chat.locator('[data-role=assistant]')).toHaveAttribute('data-task-phase','failed');
  await expect(chat.locator('[data-cli-input]')).toHaveCount(0);
  expect((await calls()).filter(c=>c.command!=='watch_execution').map(c=>c.command)).toEqual(['submit_execution']);
  expect(errors).toEqual([]);
});

test('Z09 switching areas invalidates delayed readback and all retries',async({page})=>{
  const {input,send,chat,calls,errors}=await desktop(page);
  await page.evaluate(()=>{Object.assign(Reflect.get(window,'probe'),{structured:true,loss:true,misses:2,delayRead:true});});
  await input.fill('测试任务');await send.click();
  await expect.poll(()=>page.evaluate(()=>!!Reflect.get(window,'probe').releaseRead)).toBe(true);
  await page.locator('[data-area=parallel]').click();await expect(chat.locator('[data-role=assistant]')).toHaveCount(0);
  await page.evaluate(()=>{const p=Reflect.get(window,'probe');p.releaseRead();p.late();});
  await expect(chat.locator('[data-queue-action=reconnect]')).toHaveCount(0);
  await expect(chat.locator('[data-role=assistant]')).toHaveCount(0);
  expect((await calls()).map(c=>c.command)).toEqual(['submit_execution','watch_execution']);expect(errors).toEqual([]);
});

for (const fast of ['saved','missing']) test(`task process: watch missed, ${fast} evidence never replays input`, async ({page}) => {
  const {chat,input,send,calls,errors}=await desktop(page);
  await page.evaluate(fast=>{ Object.assign(Reflect.get(window,'probe'),{structured:true,fast}); },fast);
  await input.fill('测试任务'); await send.click();
  const reply=chat.locator('[data-role=assistant]');
  await expect(reply).toHaveAttribute('data-task-phase',fast==='saved'?'succeeded':'review');
  await expect(reply).toHaveCount(1);
  if(fast==='saved') await expect(reply.locator('[data-final-part]')).toHaveText('订阅前已保存');
  else {
    await expect(reply).toContainText('待核对');
    await expect(reply.locator('.task-answer')).toHaveCount(0);
    await expect(reply).not.toContainText('已完成');
  }
  expect((await calls()).map(c=>c.command)).toEqual(['submit_execution','watch_execution']);
  expect(errors).toEqual([]);
});

test('process timestamps: each request keeps its own time through usage revisions and history', async ({page},info)=>{
  const {chat,submit,push,errors}=await desktop(page);
  const start=await page.evaluate(()=>{
    const submittedAtMs=new Date(2026,11,28,9,7,0).getTime();
    Object.assign(Reflect.get(window,'probe'),{structured:true,submittedAtMs});
    return submittedAtMs;
  });
  await submit();
  const executionId=await page.evaluate(()=>Reflect.get(window,'probe').owner.executionId);
  const elapsed=[2000,5000,72000];
  const receipt=(n:number,rev=1)=>push({type:'request',modelRequestId:`m${n}`,request:{
    executionId,modelRequestId:`m${n}`,ordinal:n,origin:'main',state:'completed',usageRevision:rev,
    completedAtMs:start+elapsed[n]!,elapsedMs:elapsed[n],usage:{input:1557,output:rev,cached:8443,cacheWrite:0},
  }});
  const reply=chat.locator('[data-role=assistant]'), process=reply.locator('.task-process__body');
  const rows=process.locator('.assistantUsageFooter_07S1Yg');
  for(const n of [0,1,2]){
    await receipt(n);
    await push({type:'text',segment:n,modelRequestId:`m${n}`,delta:n===2?'完成':'检查文件'});
  }
  await expect(rows).toHaveCount(3);
  await expect(rows.last().locator('time')).toHaveAttribute('data-local','2026-12-28 09:08:12');
  await expect(rows.last().locator('time')).toHaveAttribute('data-elapsed','1 分 12 秒');
  await expect(rows.first().locator('time')).toHaveAttribute('data-elapsed','2 秒');
  await receipt(0,2);
  await expect(rows.first()).toContainText(/输出\s*2\s*·/);
  await push({type:'finalParts',segments:[2]});
  await push({type:'taskState',phase:'succeeded',completedAtMs:start+73000,elapsedMs:73000});
  await push({type:'terminal',outcome:'succeeded'});
  const toggle=reply.locator('.task-process__toggle');
  await expect(toggle).toHaveAttribute('aria-expanded','false');await toggle.click();
  for(const restored of [false,true]){
    if(restored){
      await page.locator('[data-area=parallel]').click();await expect(reply).toHaveCount(0);
      await page.locator('[data-area=main]').click();
    }
    await expect(rows).toHaveCount(2);
    for(const n of [0,1]){
      const row=rows.nth(n), time=row.locator(':scope > time.message-time');
      await expect(row).toContainText('84.43%');
      await expect(time).toBeVisible();
      await expect(time).toHaveAttribute('data-local',`2026-12-28 09:07:0${n===0?2:5}`);
      await expect(time).toHaveAttribute('data-elapsed',n===0?'2 秒':'5 秒');
      expect(await time.evaluate(t=>getComputedStyle(t,'::after').content)).toContain(' · ');
      expect(await time.evaluate(t=>t.previousSibling?.textContent?.endsWith('84.43%'))).toBe(true);
    }
    await expect(reply.locator('.task-answer time')).toHaveAttribute('data-local','2026-12-28 09:08:13');
    await expect(reply.locator('.task-answer time')).toHaveAttribute('data-elapsed','1 分 13 秒');
    await expect(chat.locator('[data-role=user] time[data-elapsed]')).toHaveCount(0);
  }
  await chat.locator('[data-role=messages]').screenshot({path:info.outputPath('process-times.png')});
  await page.setViewportSize({width:320,height:740});
  await expect.poll(()=>chat.locator('[data-chat-view]').evaluate(el=>el.clientWidth)).toBe(320);
  for(const row of [rows.first(),rows.last(),reply.locator('.task-answer .assistantUsageFooter_07S1Yg')]){
    expect(await row.evaluate(el=>el.scrollWidth-el.clientWidth)).toBeLessThanOrEqual(1);
  }
  await chat.locator('[data-role=messages]').screenshot({path:info.outputPath('process-times-narrow.png')});
  expect(errors).toEqual([]);
});

for (const hit of [false,true]) test(`message copy: ${hit?'high':'low'} hit rate, user bubble and restored answer`,async({page},info)=>{
  const {chat,submit,push,calls,errors,input}=await desktop(page);
  const completedAtMs=await page.evaluate(()=>{
    Object.assign(Reflect.get(window,'probe'),{structured:true,submittedAtMs:new Date(2026,11,31,23,59,58).getTime()});
    return new Date(2027,0,1,0,0,3).getTime();
  });
  await submit();
  const executionId=await page.evaluate(()=>Reflect.get(window,'probe').owner.executionId);
  const usage={input:hit?1:36927,output:36,cached:hit?99:0,cacheWrite:0};
  const request={executionId,modelRequestId:'only',ordinal:0,origin:'main',state:'completed',usageRevision:1,usage};
  const answer='说明：**保留原文**\n第二行。';
  await push({type:'request',modelRequestId:'only',request});
  await push({type:'text',segment:0,modelRequestId:'only',delta:answer});
  await push({type:'finalParts',segments:[0]});
  await expect(chat.locator('[data-role=assistant] .message-time')).toHaveCount(0);
  await push({type:'taskState',phase:'succeeded',completedAtMs});await push({type:'terminal',outcome:'succeeded'});
  const user=chat.locator('[data-role=user]'), reply=chat.locator('.task-answer');
  const foot=reply.locator('.assistantUsageFooter_07S1Yg'),copy=reply.locator('.task-final-copy');
  const userCopy=user.getByRole('button',{name:'复制',exact:true});
  const copied=()=>page.evaluate(()=>Reflect.get(window,'probe').copied);
  await expect(copy).toBeVisible();await user.hover();
  await chat.locator('[data-role=messages]').screenshot({path:info.outputPath('messages.png')});
  await expect.soft(userCopy).toHaveCount(1);
  await expect(foot.locator(':scope > .task-reply-meta > .task-final-copy')).toHaveCount(1);
  for(const restored of [false,true]) {
    if(restored){
      await page.locator('[data-area=parallel]').click();await expect(reply).toHaveCount(0);
      await page.locator('[data-area=main]').click();
    }
    await expect(copy).toHaveCount(1);await expect(foot.locator('.task-final-copy')).toHaveCount(1);
    const sent=user.locator('time.message-time'), done=foot.locator('.task-final-copy + time.message-time');
    await expect(user.locator('time.message-time + .user-message-copy')).toBeVisible();
    await expect(sent).toHaveAttribute('data-local','2026-12-31 23:59:58');
    await expect(done).toHaveAttribute('data-local','2027-01-01 00:00:03');
    await expect(done).toHaveAttribute('datetime',new Date(completedAtMs).toISOString());
    await expect(reply.locator('time.message-time')).toHaveCount(1);
    await expect(foot).toContainText(hit?'99%':'0%');
    await expect(foot.locator('.assistantUsageFooter_07S1Yg__solution')).toHaveCount(hit?0:1);
    if(!hit){
      const help=foot.locator('.assistantUsageFooter_07S1Yg__solution');
      await help.press('Enter');await expect(chat.locator('[data-role=cache-solution-dialog]')).toBeVisible();
      await page.keyboard.press('Escape');await expect(help).toBeFocused();
    }
    await expect(userCopy).toBeVisible();await expect(user.locator('button')).toHaveCount(1);
    await input.fill('保留未发送草稿');
    for(const width of [760,320]){
      const colorScheme=width===320?'light':'dark';
      await page.setViewportSize({width:width===320?320:width+550,height:820});await page.emulateMedia({colorScheme});
      await expect(chat.locator('html')).toHaveAttribute('data-theme',colorScheme);
      await expect(sent).toBeVisible();await expect(done).toBeVisible();
      await userCopy.hover();await userCopy.click();await expect.poll(copied).toBe('测试任务');
      expect(await user.evaluate(e=>{
        const b=e.querySelector('.userMessage_07S1Yg')!.getBoundingClientRect(), c=e.querySelector('button')!.getBoundingClientRect();
        return c.top>=b.bottom && Math.abs(c.right-b.right)<3 && c.width>16 && c.height>=16;
      })).toBe(true);
      if(!restored)await user.screenshot({path:info.outputPath(`user-${width}.png`)});
      await copy.hover();await copy.press('Enter');await expect.poll(copied).toBe(answer);
      await expect(input).toHaveValue('保留未发送草稿');
      const layout=await foot.evaluate(el=>{
        const node=el.querySelector('.task-final-copy')!, r=node.getBoundingClientRect(), range=el.ownerDocument.createRange();
        range.selectNodeContents(el.querySelector('.assistantUsageFooter_07S1Yg__solution')||el.firstChild!);
        const prior=Array.from(range.getClientRects()).at(-1)!;
        const stamp=el.querySelector('.message-time')!.getBoundingClientRect();
        return {inline:r.left>=prior.right && r.top<prior.bottom && r.bottom>prior.top,overflow:el.scrollWidth-el.clientWidth,
          together:stamp.left>=r.right && stamp.top<r.bottom && stamp.bottom>r.top};
      });
      expect(layout.together).toBe(true);
      if(width===760)expect(layout.inline).toBe(true);
      expect(layout.overflow).toBeLessThanOrEqual(1);
      if(!restored)await reply.screenshot({path:info.outputPath(`reply-${width}.png`)});
    }
    await page.setViewportSize({width:1120,height:740});
  }
  expect((await calls()).map(c=>c.command)).toEqual(['submit_execution','watch_execution']);expect(errors).toEqual([]);
});

for (const scoped of [false,true]) test(`task process: direct answer with ${scoped?'scoped':'turn'} usage needs no process`,async({page},info)=>{
  const {chat,submit,push,calls,errors}=await desktop(page);
  await page.evaluate(()=>Reflect.get(window,'probe').structured=true);
  await submit();
  const executionId=await page.evaluate(()=>Reflect.get(window,'probe').owner.executionId);
  const usage={input:271,output:83,cached:0,cacheWrite:null};
  const request={executionId,modelRequestId:'single',ordinal:0,origin:'main',state:'completed',usageRevision:scoped?1:0,...(scoped?{usage}:{})};
  await push({type:'request',modelRequestId:'single',request});
  const text='说明：'+ '不换行的超长文件名'.repeat(15) + '.md';
  await push({type:'text',segment:0,modelRequestId:'single',delta:text});
  await push({type:'usage',...usage});
  await push({type:'finalParts',segments:[0]});
  await push({type:'taskState',phase:'succeeded',elapsedMs:500});
  await push({type:'terminal',outcome:'succeeded'});
  const reply=chat.locator('[data-id^="cli-reply-"]');
  for (let n=0;n<2;n++) {
    await expect(reply.locator('[data-final-part]')).toHaveText(text);
    await expect(reply.locator('.task-process__toggle')).toHaveCount(0);
    await expect(reply.locator('.assistantUsageFooter_07S1Yg')).toHaveCount(1);
    await expect(reply.locator('.task-answer .assistantUsageFooter_07S1Yg')).toContainText('271');
    if(n===0){
      await page.locator('[data-area=parallel]').click(); await expect(reply).toHaveCount(0);
      await page.locator('[data-area=main]').click();
    }
  }
  await page.setViewportSize({width:320,height:740}); await page.emulateMedia({colorScheme:'light'});
  await reply.locator('.task-final-copy').hover();
  expect(await chat.locator('[data-role=messages]').evaluate(el=>el.scrollWidth-el.clientWidth)).toBeLessThanOrEqual(1);
  if(scoped) await page.screenshot({path:info.outputPath('direct-narrow.png')});
  expect((await calls()).map(c=>c.command)).toEqual(['submit_execution','watch_execution']);
  expect(errors).toEqual([]);
});

test('CC continuation: planning and numeric steps have one anchor, with only 3 promoted',async({page},info)=>{
  const {chat,input,send,push,calls,errors,stop}=await desktop(page);
  await page.evaluate(()=>{Reflect.get(window,'probe').structured=true;});
  await input.fill('@llsccai-task docs/test-three-steps.md');await send.click();
  const rows=chat.locator('[data-role=messages]');
  const reply=rows.locator('[data-role=assistant]');
  for(let n=0;n<=3;n++) {
    await expect.poll(async()=>(await calls()).filter(c=>c.command==='watch_execution').length).toBe(n+1);
    await push({type:'text',segment:0,delta:n?String(n):'计划已建立'});
    if(n===3) await push({type:'finalParts',segments:[0]});
    await push({type:'taskState',phase:n===3?'succeeded':'betweenSteps',elapsedMs:(n+1)*1000,completedAtMs:Date.UTC(2026,11,28,8,0,n)});
    await push({type:'terminal',outcome:'succeeded'});
    if(n!==3) await expect(reply.locator('.task-answer')).toHaveCount(0);
  }
  await expect(stop).toHaveCount(0);
  const toggle=reply.locator('.task-process__toggle');
  for(let i=0;i<2;i++) {
    await expect(rows.locator('[data-role=user]')).toHaveCount(1);await expect(reply).toHaveCount(1);
    await expect(toggle).toHaveAttribute('aria-expanded','false');
    await expect(reply.locator('[data-final-part]')).toHaveText('3');
    await expect(reply.locator('.task-answer > .task-reply-meta > .task-final-copy + time')).toHaveAttribute('datetime','2026-12-28T08:00:03.000Z');
    await expect(reply.locator('.task-process__body .message-time')).toHaveCount(0);
    await expect(reply.getByText('3',{exact:true})).toHaveCount(1);
    await expect(reply.getByText('1',{exact:true})).toBeHidden();
    await toggle.click();
    for(const digit of ['1','2']) {
      const text=reply.locator('.task-process__body').getByText(digit,{exact:true});
      await expect(text).toBeVisible();
      await text.evaluate(el=>{
        const s=el.ownerDocument.getSelection()!;
        s.selectAllChildren(el);el.dispatchEvent(new Event('copy',{bubbles:true,cancelable:true}));s.removeAllRanges();
      });
      await expect.poll(()=>page.evaluate(()=>Reflect.get(window,'probe').copied)).toBe(digit);
    }
    await expect(reply.locator('.task-process__body')).not.toContainText('3');
    if (!i && info.project.name==='chromium') await page.screenshot({path:info.outputPath('cc-digits.png')});
    await toggle.click();
    if(!i){await page.locator('[data-area=parallel]').click();await expect(reply).toHaveCount(0);await page.locator('[data-area=main]').click();}
  }
  expect((await calls()).map(c=>c.command)).toEqual(['submit_execution',...Array(4).fill('watch_execution')]);
  expect(errors).toEqual([]);
});

test('task process: three ordered executions share one anchor and no extra submit on remount', async ({page})=>{
  const {chat,submit,push,calls,errors,stop}=await desktop(page);
  await page.evaluate(()=>Reflect.get(window,'probe').structured=true);
  await submit();
  const rows=chat.locator('[data-role=messages]');
  const reply=rows.locator('[data-role=assistant]');
  const anchor=await reply.getAttribute('data-id');
  for (let i=1;i<=3;i++) {
    await expect.poll(async ()=> (await calls()).filter(c=>c.command==='watch_execution').length).toBe(i);
    await push({type:'text',segment:0,delta:'步骤输出'+i});
    if (i===3) await push({type:'finalParts',segments:[0]});
    await push({type:'taskState',phase:i===3?'succeeded':'betweenSteps',elapsedMs:1000*i});
    await push({type:'terminal',outcome:'succeeded'});
    await expect(reply).toHaveCount(1);
    await expect(reply).toHaveAttribute('data-id',anchor!);
    await expect(rows.locator('[data-role=user]')).toHaveCount(1);
    if(i!==3) {
      await expect(reply).not.toContainText(/已完成|本步骤已完成/);
      await expect(reply.locator('.task-answer')).toHaveCount(0);
    }
  }
  await expect(stop).toHaveCount(0);
  for(let check=0;check<2;check++) {
    await expect(reply).toHaveCount(1);
    await expect(reply.locator('.task-process__toggle')).toHaveAttribute('aria-expanded','false');
    await expect(reply.locator('.task-answer [data-final-part]')).toHaveText('步骤输出3');
    await expect(reply.locator('.task-process__body')).toContainText('步骤输出1');
    await expect(reply.locator('.task-process__body')).toContainText('步骤输出2');
    await expect(reply.locator('.task-process__body')).not.toContainText('步骤输出3');
    expect((await reply.getAttribute('data-execution-aliases'))?.split(' ')).toHaveLength(3);
    if (!check) {
      await page.locator('[data-area=parallel]').click(); await expect(reply).toHaveCount(0);
      await page.locator('[data-area=main]').click();
    }
  }
  expect((await calls()).map(c=>c.command)).toEqual(['submit_execution','watch_execution','watch_execution','watch_execution']);
  expect(errors).toEqual([]);
});

test('task process: a confirmed stop folds partial output once and the next message sends immediately',async({page},info)=>{
  const {chat,submit,push,calls,errors,stop,input,send}=await desktop(page);
  await page.evaluate(()=>Reflect.get(window,'probe').structured=true);
  await submit();
  const reply=chat.locator('[data-role=messages] [data-role=assistant]').first();
  const toggle=reply.locator('.task-process__toggle');
  const partial='中途停止的输出：' + 'long-file-name-'.repeat(12);
  await push({type:'text',segment:0,delta:partial});
  await expect(toggle).toHaveAttribute('aria-expanded','true');
  await stop.click();
  await expect(toggle).toHaveAttribute('aria-expanded','true');
  await push({type:'taskState',phase:'cancelled',elapsedMs:2100});
  await push({type:'terminal',outcome:'cancelled'});
  await expect(toggle).toHaveAttribute('aria-expanded','false');
  await expect(toggle).toContainText('已停止');
  await expect(reply.locator('.task-answer,.task-notice')).toHaveCount(0);
  await expect(stop).toHaveCount(0); await expect(input).toBeEditable();
  await toggle.hover();await page.screenshot({path:info.outputPath('stopped.png')});
  await page.setViewportSize({width:320,height:740});await page.emulateMedia({colorScheme:'light'});
  await expect(chat.locator('html')).toHaveAttribute('data-theme','light');
  await toggle.press('Enter');await expect(reply.getByText(partial,{exact:true})).toBeVisible();
  expect(await reply.evaluate(el=>el.scrollWidth-el.clientWidth)).toBeLessThanOrEqual(1);
  await page.screenshot({path:info.outputPath('stopped-narrow.png')});
  await input.fill('下一条直接发送');await expect(send).toBeEnabled();
  await input.press('Enter');
  await expect.poll(async()=>(await calls()).filter(c=>c.command==='watch_execution').length).toBe(2);
  await expect(stop).toBeVisible();
  const log=await calls();
  expect(log.filter(c=>c.command==='submit_execution').map(c=>c.args.input.text)).toEqual(['测试任务','下一条直接发送']);
  expect(log.map(c=>c.command)).toEqual(['submit_execution','watch_execution','stop_execution','submit_execution','watch_execution']);
  await expect(toggle).toHaveAttribute('aria-expanded','true');expect(errors).toEqual([]);
});

for (const outcome of ['failed','unknown','cancelled'] as const) test(`task process: ${outcome} cannot turn progress into an answer or reopen a control`,async({page})=>{
  const {chat,submit,push,calls,errors}=await desktop(page);
  await page.evaluate(()=>Reflect.get(window,'probe').structured=true);
  await submit();
  const reply=chat.locator('[data-role=messages] [data-role=assistant]');
  await push({type:'text',segment:0,delta:'只完成检查'});
  await reply.locator('.task-process__toggle').click();
  await push({type:'permission',requestId:'permit',name:'Read',input:{file_path:'sample.ts'}});
  await expect(chat.locator('.ask-modal')).toBeVisible();
  await push({type:'closed',requestId:'permit',resolution:'expired'});
  await expect(chat.locator('.ask-modal')).toHaveCount(0);
  await push({type:'question',requestId:'question',questions:[{question:'是否继续？',options:[{label:'是'},{label:'否'}]}]});
  await expect(chat.locator('.ask-modal')).toBeVisible();
  await push({type:'closed',requestId:'question',resolution:'expired'});
  if (outcome==='failed') await push({type:'relayIssue',code:'ZC_TOOL_UNAVAILABLE'});
  await push({type:'taskState',phase:outcome==='unknown'?'review':outcome,elapsedMs:2000});
  await push({type:'terminal',outcome});
  for (let check=0; check<2; check++) {
    await expect(reply).toHaveCount(1);
    await expect(reply.locator('.task-answer')).toHaveCount(0);
    await expect(reply).toContainText(outcome==='failed'?'失败':outcome==='unknown'?'待核对':'已停止');
    if (outcome === 'cancelled') {
      await expect(reply.locator('.task-process__toggle')).toHaveAttribute('aria-expanded','false');
      await expect(reply.getByText('只完成检查',{exact:true})).toBeHidden();
    } else await expect(reply.getByText('只完成检查',{exact:true})).toBeVisible();
    if(outcome==='failed') await expect(reply.getByText('模型请求了本轮不可用的工具，已阻止调用。',{exact:true})).toHaveCount(1);
    await expect(chat.locator('.ask-modal')).toHaveCount(0);
    if(!check) {
      await page.locator('[data-area=parallel]').click(); await expect(reply).toHaveCount(0);
      await page.locator('[data-area=main]').click();
    }
  }
  expect((await calls()).map(c=>c.command)).toEqual(['submit_execution','watch_execution']);
  expect(errors).toEqual([]);
});

test('task process: Read preview follows its call until success and is never reloaded by path',async({page},info)=>{
  const {chat,submit,push,calls,errors}=await desktop(page);
  await page.evaluate(()=>Reflect.get(window,'probe').structured=true);
  await submit();
  const url=await riverPng(page);
  const reply=chat.locator('[data-id^="cli-reply-"]');
  const executionId=await page.evaluate(()=>Reflect.get(window,'probe').owner.executionId);
  const modelRequestId='read-request';
  const request={executionId,modelRequestId,ordinal:0,origin:'main',state:'completed'};
  await push({type:'request',modelRequestId,request:{...request,usageRevision:0}});
  await push({type:'text',segment:0,modelRequestId,delta:'准备预览'});
  await push({type:'tool',segment:1,modelRequestId,id:'img',name:'Read',input:{file_path:'/private/example.png'}});
  await push({type:'toolResult',segment:1,modelRequestId,id:'img',failed:false,content:[{type:'image',source:{type:'base64',media_type:'image/png',data:url.split(',')[1]}}]});
  const preview=reply.locator('.chat-image-preview img');
  await expect(preview).toBeVisible();
  expect(await preview.evaluate(el=>el.getBoundingClientRect().height)).toBe(200);
  const original=await preview.elementHandle();
  await preview.click();
  const enlarged=page.locator('dialog.image-preview img');
  await expect(enlarged).toBeVisible();
  expect(await enlarged.evaluate(el=>el.getBoundingClientRect().height)).toBeGreaterThan(200);
  await page.keyboard.press('Escape');
  await expect(enlarged).toHaveCount(0);
  await push({type:'request',modelRequestId,request:{...request,usageRevision:1,usage:{input:12,output:4,cached:72,cacheWrite:0}}});
  await push({type:'thinking',segment:2,delta:'检查文件'});
  await push({type:'tool',segment:3,id:'cmd',name:'Bash',input:{command:'echo ok'}});
  await push({type:'toolResult',segment:3,id:'cmd',failed:false,content:'ok'});
  await expect(reply.locator('[data-tool-name=Bash]')).toBeVisible();
  await page.screenshot({path:info.outputPath('read-running.png')});
  await expect(reply.locator('.task-answer')).toHaveCount(0);
  const process=reply.locator('.task-process__body');
  await expect(process.locator('.task-tool:has([data-tool-name=Read]) img')).toBeVisible();
  expect(await process.locator('img,.assistantUsageFooter_07S1Yg,.thinking-disclosure__anchor,[data-tool-name=Bash]')
    .evaluateAll(nodes=>nodes.map(n=>n.closest<HTMLElement>('[data-task-segment]')?.dataset.taskSegment)))
    .toEqual(['cli-1','cli-usage-read-request','cli-2','cli-3'].map(id=>`${executionId}:${id}`));
  await reply.locator('.task-process__toggle').click();await expect(preview).toBeHidden();
  await reply.locator('.task-process__toggle').click();await expect(preview).toBeVisible();
  await push({type:'text',segment:4,delta:'已读取'});
  await push({type:'finalParts',segments:[4]});
  await push({type:'taskState',phase:'succeeded',elapsedMs:1000});
  await push({type:'terminal',outcome:'succeeded'});
  await expect(reply.locator('.task-process__toggle')).toHaveAttribute('aria-expanded','false');
  const img=reply.locator('.task-answer .chat-image-preview img');
  await expect(img).toHaveCount(1);
  expect(await img.evaluate((el,first)=>el===first,original)).toBe(true);
  await img.click();
  await expect(page.locator('dialog.image-preview img')).toHaveAttribute('src',url);
  await page.keyboard.press('Escape'); await reply.locator('.task-process__toggle').click();
  await expect(reply.locator('img')).toHaveCount(1);
  await page.locator('[data-area=parallel]').click();await expect(reply).toHaveCount(0);
  await page.locator('[data-area=main]').click();await expect(reply).toContainText('已读取');
  await expect(reply.locator('img')).toHaveCount(0); await expect(reply).not.toContainText(/base64|private|iVBOR/);
  expect((await calls()).map(c=>c.command)).toEqual(['submit_execution','watch_execution']);
  expect(errors).toEqual([]);
});

for (const phase of ['failed','cancelled'] as const) test(`task process: consecutive Read previews stay with their tools when ${phase}`,async({page},info)=>{
  const {chat,submit,push,calls,errors}=await desktop(page);
  await page.evaluate(()=>Reflect.get(window,'probe').structured=true);
  await submit();
  const executionId=await page.evaluate(()=>Reflect.get(window,'probe').owner.executionId);
  const modelRequestId='images';
  await push({type:'request',modelRequestId,request:{executionId,modelRequestId,ordinal:0,origin:'main',state:'completed',usageRevision:0}});
  const reply=chat.locator('[data-id^="cli-reply-"]');
  const rows=reply.locator('.task-process__body .task-tool');
  const urls=[await riverPng(page),await riverPng(page,true)];
  for (const segment of [0,1,2]) {
    await push({type:'tool',segment,modelRequestId,id:`read-${segment}`,name:'Read',input:{file_path:`example-${segment}.png`}});
  }
  // Finish the reads out of order. A plain Read next to an image must not hide it in a group.
  for (const segment of [2,0,1]) {
    const url=urls[segment-1];
    await push({type:'toolResult',segment,modelRequestId,id:`read-${segment}`,failed:false,
      content:url?[{type:'image',source:{type:'base64',media_type:'image/png',data:url.split(',')[1]}},{type:'text',text:'image detail'}]:'text'});
  }
  await expect(rows).toHaveCount(3);
  await expect(rows.first().locator('img')).toHaveCount(0);
  for (const [i,url] of urls.entries()) {
    const image=rows.nth(i+1).locator('img');
    await expect(image).toBeVisible();
    await expect(image).toHaveAttribute('src',url);
    const size=await image.evaluate((el: HTMLImageElement)=>({height:el.getBoundingClientRect().height,
      ratio:(el.clientWidth/el.clientHeight)/(el.naturalWidth/el.naturalHeight)}));
    expect(size.height).toBe(200);
    expect(size.ratio).toBeCloseTo(1,2);
  }
  expect((await calls()).map(c=>c.command)).toEqual(['submit_execution','watch_execution']);
  const line=rows.nth(1).locator('.task-tool-line');
  await line.click();
  await expect(rows.nth(1).locator('.task-tool__body')).toContainText('image detail');
  await expect(rows.nth(1).locator('.chat-read-images')).toHaveCount(1);
  await line.click();
  await expect(rows.nth(1).locator('img')).toBeVisible();
  await page.setViewportSize({width:320,height:840});await page.emulateMedia({colorScheme:'light'});
  await expect.poll(()=>chat.locator('[data-chat-view]').evaluate(el=>el.clientWidth)).toBe(320);
  expect(await reply.evaluate(el=>el.scrollWidth-el.clientWidth)).toBeLessThanOrEqual(1);
  await page.screenshot({path:info.outputPath('reads-narrow.png')});
  await push({type:'taskState',phase});await push({type:'terminal',outcome:phase});
  await expect(reply).toHaveAttribute('data-task-phase',phase);
  await expect(reply.locator('.task-answer')).toHaveCount(0);
  await expect(reply.locator('img')).toHaveCount(2);
  if (phase==='cancelled') {
    await expect(rows.nth(1).locator('img')).toBeHidden();
    await reply.locator('.task-process__toggle').click();
  }
  await expect(rows.nth(1).locator('img')).toBeVisible();
  expect((await calls()).filter(c=>c.command==='tool_detail').map(c=>c.args.call)).toEqual(['read-1']);
  expect(errors).toEqual([]);
});

test('Z13 live second turn missing on disk: read fault, review, clear and remount',async({page},info)=>{
  const {chat,input,submit,push,calls,errors}=await desktop(page);
  await page.evaluate(()=>Object.assign(Reflect.get(window,'probe'),{gap:true,structured:true,loss:true,misses:0,readFault:true}));
  await submit();await input.fill('仅保留草稿');
  await push({type:'text',segment:0,delta:'已保存的第一步'});
  await push({type:'taskState',phase:'betweenSteps'});await push({type:'terminal',outcome:'succeeded'});
  await expect.poll(async()=> (await calls()).filter(c=>c.command==='watch_execution').length).toBe(2);
  await push({type:'text',segment:0,delta:'仅实时片段'});
  const reply=chat.locator('[data-role=assistant]');
  await expect(reply).toContainText('仅实时片段');
  await push({type:'taskState',phase:'review'});await push({type:'terminal',outcome:'unknown'});
  await expect(reply).toHaveAttribute('data-task-revision','2999999');
  await chat.locator('[data-queue-action=retry-step]').click();
  await chat.locator('[data-queue-action=pause]').click();
  await chat.locator('[data-role=task-restore-clear]').press('Enter');
  const check=async()=>{
    await expect(reply).toHaveCount(1);await expect(reply).toHaveAttribute('data-task-phase','cleared');
    await expect(reply).toHaveAttribute('data-task-revision','3000000');await expect(reply).toHaveAttribute('data-pending','false');
    await expect(reply).toContainText('已保存的第一步');await expect(reply).not.toContainText('仅实时片段');
    await expect(chat.locator('[data-final-part],.task-final-copy,[data-queue-action=retry-step],[data-role=flow-countdown]')).toHaveCount(0);
  };
  await check();await expect(input).toHaveValue('@llsccai-task 仅保留草稿');
  if(info.project.name==='chromium')await page.screenshot({path:info.outputPath('verified-gap.png')});
  await page.locator('[data-area=parallel]').click();await expect(reply).toHaveCount(0);
  await page.locator('[data-area=main]').click();await check();
  expect((await calls()).filter(c=>c.command!=='watch_execution').map(c=>c.args.change?.action??c.command)).toEqual(['submit_execution','retryStep','clearFlow']);
  expect(errors).toEqual([]);
});

for (const lost of [false,true]) test(`Z13 verified checkpoint, failed read, review and clear: lost=${lost}`,async({page})=>{
  const {chat,input,send,push,calls,errors}=await desktop(page);
  await page.evaluate(lost=>{Object.assign(Reflect.get(window,'probe'),{structured:true,successor:'verified',gap:true,loss:true,misses:lost?20:0,readFault:true});},lost);
  await input.fill('@llsccai-task 故障交错');await send.click();
  await expect.poll(async()=> (await calls()).filter(c=>c.command==='watch_execution').length).toBeGreaterThan(0);
  if (lost) await expect.poll(()=>page.evaluate(()=>Reflect.get(window,'probe').observed)).toBe(true);
  await push({type:'text',segment:0,delta:'已保存的第一步'});
  await push({type:'taskState',phase:'betweenSteps'});await push({type:'terminal',outcome:'succeeded'});
  const retry=chat.locator('[data-queue-action=retry-step]');await expect(retry).toHaveCount(1);
  expect(await page.evaluate(()=>Reflect.get(window,'probe').readErrors)).toBe(1);
  await expect(chat.locator('[data-cli-input],[data-final-part],.ask-modal')).toHaveCount(0);
  const expected=await page.evaluate(()=>{const p=Reflect.get(window,'probe');return {action:'retryStep',version:p.reviewVersion,executionId:p.successorId};});
  expect((await calls()).filter(c=>c.command!=='watch_execution').map(c=>c.command)).toEqual(['submit_execution']);
  await retry.click();const open=chat.locator('[data-queue-action=pause]');await open.click();
  await chat.locator('[data-role=task-restore-clear]').click();
  const reply=chat.locator('[data-role=assistant]');await expect(reply).toHaveAttribute('data-task-phase','cleared');
  if(lost)await page.evaluate(()=>Reflect.get(window,'probe').late());
  await expect(reply).not.toContainText('旧通道');await expect(reply).toContainText('已保存的第一步');
  await expect(reply).toHaveAttribute('data-pending','false');await expect(chat.locator('[data-role=flow-countdown]')).toHaveCount(0);
  await page.locator('[data-area=parallel]').click();await expect(reply).toHaveCount(0);await page.locator('[data-area=main]').click();
  await expect(reply).toHaveAttribute('data-task-phase','cleared');
  const ops=(await calls()).filter(c=>c.command!=='watch_execution');expect(ops.map(c=>c.args.change?.action??c.command)).toEqual(['submit_execution','retryStep','clearFlow']);
  expect(ops[1]?.args.change).toEqual(expected);expect(errors).toEqual([]);
});

test('Z13 authoritative queue pause changes phase but not content revision',async({page},info)=>{
  const {chat,submit,push,input,calls,errors}=await desktop(page);
  await page.evaluate(()=>Object.assign(Reflect.get(window,'probe'),{park:true,structured:true,loss:true,misses:0}));
  await submit();await input.fill('暂停期间保留');
  await push({type:'text',segment:0,delta:'原文不变'});await push({type:'taskState',phase:'betweenSteps'});await push({type:'terminal',outcome:'succeeded'});
  const reply=chat.locator('[data-role=assistant]'),toggle=reply.locator('.task-process__toggle');
  await expect(reply).toHaveAttribute('data-task-phase','betweenSteps');await expect(chat.locator('[data-role=flow-countdown]')).toHaveCount(1);
  await toggle.hover();await toggle.press('Space');await expect(toggle).toHaveAttribute('aria-expanded','false');
  await page.evaluate(()=>Reflect.get(window,'probe').pauseNow());
  await expect(chat.locator('[data-role=flow-countdown]')).toHaveCount(0);await expect(reply).toHaveAttribute('data-task-phase','paused');
  await expect(reply).toHaveAttribute('data-task-revision','1999999');await expect(reply).toHaveAttribute('data-pending','false');
  await expect(toggle).toHaveAttribute('aria-expanded','false');await toggle.press('Enter');await expect(reply).toContainText('原文不变');
  await expect(input).toHaveValue('暂停期间保留');
  if(info.project.name==='chromium')await page.screenshot({path:info.outputPath('same-revision.png')});
  await page.locator('[data-area=parallel]').click();await expect(reply).toHaveCount(0);await page.locator('[data-area=main]').click();
  await expect(reply).toHaveAttribute('data-task-phase','paused');expect((await calls()).map(c=>c.command)).toEqual(['submit_execution','watch_execution']);expect(errors).toEqual([]);
});

test('Z13 rebuilt native todos reject delayed high revisions in the desktop bridge', async({page})=>{
  const {chat,submit,input,calls,errors}=await desktop(page);await submit();await input.fill('草稿');
  const panel=chat.locator('[data-role=claude-todo-panel]');
  const send=(revision:number,text:string,rebuild?:number)=>page.evaluate(({revision,text,rebuild})=>{
    const p=Reflect.get(window,'probe');p.todos(revision,text?[{content:text,status:'pending'}]:[],rebuild?{rebuild}:{});
  },{revision,text,rebuild});
  await send(99,'旧清单');await expect(panel).toContainText('旧清单');await send(1,'可信重建',2);await expect(panel).toContainText('可信重建');
  await send(101,'旧清单');await send(120,'旧重建',1);await expect(panel).toContainText('可信重建');
  await send(2,'已更新',2);await expect(panel).toContainText('已更新');await send(1,'',3);await send(500,'迟到',2);
  await expect(panel).toHaveCount(0);await expect(input).toHaveValue('草稿');
  expect((await calls()).map(c=>c.command)).toEqual(['submit_execution','watch_execution']);expect(errors).toEqual([]);
});

test('Z17 validated TodoWrite summaries keep order and failures on remount', async({page},info)=>{
  const {chat,submit,input,push,calls,errors}=await desktop(page);
  await page.evaluate(()=>{Reflect.get(window,'probe').structured=true;});
  await submit();
  const reply=chat.locator('[data-role=assistant]');
  const panel=chat.locator('[data-role=claude-todo-panel]');
  const tools=reply.locator('[data-tool-name=TodoWrite]');
  const group=reply.locator('.task-tools__toggle');
  const statuses=()=>tools.evaluateAll(rows=>rows.map(row=>row.getAttribute('data-tool-status')));
  const owner=await page.evaluate(()=>Reflect.get(window,'probe').owner.executionId);
  const modelRequestId='todo-main';
  await push({type:'request',modelRequestId,request:{executionId:owner,modelRequestId,ordinal:0,origin:'main',state:'completed',usageRevision:0}});
  for(let segment=0;segment<3;segment++) await push({type:'tool',segment,id:`t-${segment}`,name:'TodoWrite',modelRequestId});
  // Invalid and foreign receipts never become native result packets.
  await group.click();await expect.poll(statuses).toEqual(['running','running','running']);
  await expect(panel).toHaveCount(0);await input.fill('保留草稿');
  for(let segment=0;segment<3;segment++) {
    await push({type:'toolResult',segment,id:`t-${segment}`,failed:segment===1,content:null,modelRequestId});
    if(segment!==1) await page.evaluate(n=>Reflect.get(window,'probe').todos(n,[{content:n===1?'第一个结果':'第三个结果：'+'长文本'.repeat(32),status:'completed'}]),segment===0?1:2);
    if(segment===1) await expect(panel).toContainText('第一个结果');
  }
  const check=async()=>{
    await expect(group).toContainText('1 条失败');
    if(await group.getAttribute('aria-expanded')==='false')await group.click();
    await expect(tools.first()).toBeVisible();
    await expect.poll(statuses).toEqual(['success','failed','success']);
    await expect(panel).toContainText('第三个结果');await expect(panel).not.toContainText('第一个结果');
    await expect(panel).toContainText('1/1');
  };
  await check();await expect(input).toHaveValue('保留草稿');
  await push({type:'taskState',phase:'succeeded'});await push({type:'terminal',outcome:'succeeded'});
  await page.locator('[data-area=parallel]').click();await expect(reply).toHaveCount(0);
  await page.locator('[data-area=main]').click();await check();
  await expect(input).toHaveValue('保留草稿');
  await expect(page.locator('.layout-notice')).toContainText('CLI 空闲');
  await group.hover();await group.focus();await group.press('Space');await expect(group).toHaveAttribute('aria-expanded','false');
  await group.press('Enter');await expect(group).toHaveAttribute('aria-expanded','true');
  await page.setViewportSize({width:320,height:800});
  // CSS applies before the WebKit media-query listeners hide both side panes.
  await expect(page.locator('.workspace-shell[data-left=false][data-right=false]')).toBeVisible();
  await expect.poll(()=>chat.locator('body').evaluate(el=>el.ownerDocument.documentElement.clientWidth)).toBe(320);
  await group.hover();await expect(tools.last()).toBeVisible();
  const overflow=await panel.evaluate(el=>el.scrollWidth-el.clientWidth);
  expect(overflow).toBeLessThanOrEqual(1);
  const loads=await page.evaluate(()=>Reflect.get(window,'probe').loads);
  await page.screenshot({path:info.outputPath('z17-summary.png')});
  const ops=(await calls()).map(c=>c.command);
  console.log('Z17 summary',info.project.name, {overflow,loads,ops,errors:errors.length});
  expect(ops).toEqual(['submit_execution','watch_execution']);expect(errors).toEqual([]);
});

test('Z10 desktop updates only a checked native todo projection; replay is read-only',async({page},info)=>{
  const {chat,submit,input,push,calls,errors}=await desktop(page);
  await page.evaluate(()=>{Reflect.get(window,'probe').structured=true;});await submit();
  const panel=chat.locator('[data-role=claude-todo-panel]');
  await push({type:'tool',segment:0,id:'t',name:'TodoWrite',input:{todos:[{content:'private-canary',status:'pending'}]}});
  await push({type:'toolResult',segment:0,id:'t',failed:true,content:'private-result'});
  await expect(panel).toHaveCount(0);await input.fill('本地草稿');
  await page.evaluate(()=>{const p=Reflect.get(window,'probe');p.todos(1,[{content:'公开摘要',status:'pending'}]);p.todos(2,[],{queueId:'other'});p.todos(5,[],{contextGeneration:8});});
  await expect(panel).toContainText('公开摘要');await expect(input).toHaveValue('本地草稿');
  await expect(chat.locator('body')).not.toContainText('private-canary');await expect(chat.locator('body')).not.toContainText('private-result');
  await page.evaluate(()=>Reflect.get(window,'probe').todos(2,[{content:'公开摘要',status:'completed'}]));
  await expect(panel).toContainText('1/1');await push({type:'taskState',phase:'succeeded'});await push({type:'terminal',outcome:'succeeded'});
  await page.locator('[data-area=parallel]').click();await expect(panel).toHaveCount(0);
  await page.locator('[data-area=main]').click();await expect(panel).toContainText('1/1');await expect(panel).toContainText('公开摘要');
  if(info.project.name==='chromium')await page.screenshot({path:info.outputPath('desktop-todo.png')});
  expect((await calls()).map(c=>c.command)).toEqual(['submit_execution','watch_execution']);expect(errors).toEqual([]);
});


test('Z10 missed watch and lost ticket: review only, then clear preserves independent todos', async({page},info)=>{
  const {input,send,calls,errors,chat,push}=await desktop(page);
  await page.evaluate(()=>{Object.assign(Reflect.get(window,'probe'),{structured:true,loss:true,misses:20,lostTicket:true});});
  await input.fill('@llsccai-task 核对');await send.click();
  await expect.poll(()=>page.evaluate(()=>Reflect.get(window,'probe').observed)).toBe(true);
  await push({type:'text',segment:0,delta:'已保存的过程'});
  await page.evaluate(()=>Reflect.get(window,'probe').todos(1,[{content:'独立待办',status:'pending'}]));
  await push({type:'taskState',phase:'paused'});await push({type:'terminal',outcome:'succeeded'});
  const reply=chat.locator('[data-role=assistant]'), panel=chat.locator('[data-role=claude-todo-panel]');
  await expect(reply).toHaveAttribute('data-task-phase','paused');await expect(panel).toContainText('独立待办');
  await expect(chat.locator('[data-auto-continue]')).toBeVisible();
  await expect(chat.locator('[data-role=flow-countdown]')).toHaveCount(0);
  await expect(chat.locator('[data-role=flow-status]')).toContainText('1/3');
  const resume=chat.locator('[data-queue-action=pause]');await resume.click();
  await chat.locator('[data-role=task-restore-dismiss]').click();
  expect((await calls()).filter(c=>c.command!=='watch_execution').map(c=>c.command)).toEqual(['submit_execution']);
  await resume.click();await chat.locator('[data-role=task-restore-clear]').click();
  await expect(reply).toHaveAttribute('data-task-phase','cleared');await expect(reply).toContainText('已清除');
  await expect(reply).toContainText('已保存的过程');await expect(panel).toContainText('独立待办');
  await expect(chat.locator('[data-role=task-flow-todo-panel],[data-final-part],.task-final-copy')).toHaveCount(0);
  await page.evaluate(()=>Reflect.get(window,'probe').late());
  await page.locator('[data-area=parallel]').click();await expect(panel).toHaveCount(0);
  await page.locator('[data-area=main]').click();await expect(panel).toContainText('独立待办');
  await expect(reply).toHaveAttribute('data-task-phase','cleared');await expect(reply).not.toContainText('旧通道');
  if(info.project.name==='chromium')await page.screenshot({path:info.outputPath('desktop-cleared.png')});
  const ops=(await calls()).filter(c=>c.command!=='watch_execution');expect(ops.map(c=>c.command)).toEqual(['submit_execution','change_queue']);
  expect(ops[1]?.args.change.action).toBe('clearFlow');expect(errors).toEqual([]);
});

for (const successor of ['verified','missing','foreign','generation']) test(`Z12 missed checkpoint and held successor: ${successor}`,async({page},info)=>{
  const {input,send,chat,push,calls,errors}=await desktop(page);
  await page.evaluate(successor=>{Object.assign(Reflect.get(window,'probe'),{structured:true,successor,loss:true,misses:20});},successor);
  await input.fill('@llsccai-task 核对');await send.click();
  await expect.poll(()=>page.evaluate(()=>Reflect.get(window,'probe').observed)).toBe(true);
  await push({type:'text',segment:0,delta:'先前的步骤'});
  await push({type:'taskState',phase:'betweenSteps'});await push({type:'terminal',outcome:'succeeded'});
  const hold=chat.locator('[data-queue-action=hold]'),retry=chat.locator('[data-queue-action=retry-step]');
  const reconnect=chat.locator('[data-queue-action=reconnect]');
  if(successor==='verified') {
    await expect(hold).toHaveCount(1);await expect(retry).toBeVisible();await expect(reconnect).toHaveCount(0);
    await expect(chat.locator('[data-role=assistant]')).toHaveAttribute('data-task-phase','review');
    await expect(chat.locator('[data-role=flow-status]')).toContainText('请先核对上次执行，避免重复操作');
    await expect(chat.locator('[data-role=flow-countdown]')).toHaveCount(0);
  } else {
    await expect(reconnect).toBeVisible();await expect(hold).toHaveCount(0);await expect(retry).toHaveCount(0);
  }
  await page.evaluate(()=>Reflect.get(window,'probe').late());
  await expect(chat.locator('[data-role=messages]')).not.toContainText('旧通道');
  await expect(chat.locator('[data-cli-input],[data-final-part],.ask-modal')).toHaveCount(0);
  expect((await calls()).filter(c=>c.command!=='watch_execution').map(c=>c.command)).toEqual(['submit_execution']);
  if(successor==='verified') {
    await retry.hover();await retry.focus();
    if(info.project.name==='chromium')await page.screenshot({path:info.outputPath('successor.png')});
    await retry.press('Enter');await expect(retry).toHaveCount(0);
    await expect(chat.locator('[data-role=flow-status]')).toContainText('1/3');
    await expect(chat.locator('[data-cli-input]')).toHaveCount(1);await expect(input).toBeEditable();
    const next=await page.evaluate(()=>{const p=Reflect.get(window,'probe');return {action:'retryStep',version:p.reviewVersion,executionId:p.successorId};});
    expect((await calls()).filter(c=>c.command==='change_queue').map(c=>c.args.change)).toEqual([next]);
    expect((await calls()).filter(c=>!['watch_execution','change_queue'].includes(c.command)).map(c=>c.command)).toEqual(['submit_execution']);
  }
  expect(errors).toEqual([]);
});

async function completedRead(page:Parameters<typeof desktop>[0],cfg:Record<string,unknown>,structured=true) {
  const ui=await desktop(page);
  await page.evaluate(({cfg,structured})=>{Object.assign(Reflect.get(window,'probe'),{structured,loss:true,misses:0,afterTerminal:cfg});},{cfg,structured});
  await ui.submit();await ui.input.fill('终态后保留草稿');
  const executionId=await page.evaluate(()=>Reflect.get(window,'probe').owner.executionId);
  await ui.push({type:'request',modelRequestId:'r',request:{executionId,modelRequestId:'r',ordinal:0,origin:'main',state:'completed',usageRevision:0}});
  await ui.push({type:'text',segment:0,modelRequestId:'r',delta:'唯一回复'});await ui.push({type:'finalParts',segments:[0]});
  await ui.push({type:'taskState',phase:'succeeded'});await ui.push({type:'terminal',outcome:'succeeded'});
  const reads=()=>page.evaluate(()=>Reflect.get(window,'probe').afterTerminal.reads);
  await expect.poll(reads).toBeGreaterThanOrEqual(1);
  return {...ui,reads,again:ui.chat.locator('[data-queue-action=reconnect]')};
}

for(const structured of [true,false]) test(`Z12 terminal read failure recovers once: structured=${structured}`,async({page})=>{
  const {chat,input,send,calls,errors,reads,again}=await completedRead(page,{failures:1},structured);
  await expect.poll(reads).toBe(2);await expect(chat.locator('[data-cli-input]')).toHaveCount(1);
  await expect(input).toBeEditable();await expect(again).toHaveCount(0);
  await expect(input).toHaveValue('终态后保留草稿');await expect(chat.locator('[data-role=assistant]')).toHaveCount(1);
  await expect(chat.locator('[data-role=assistant]')).toContainText('唯一回复');
  expect((await calls()).map(c=>c.command)).toEqual(['submit_execution','watch_execution']);
  await input.fill('明确发送下一项');await send.click();
  await expect.poll(async()=> (await calls()).filter(c=>c.command==='submit_execution').length).toBe(2);
  expect(errors).toEqual([]);
});

test('Z12 bounded read-only retry, stale version and explicit reread',async({page},info)=>{
  const {input,chat,calls,errors,reads,again}=await completedRead(page,{failures:3,stale:true});
  await expect(again).toHaveAccessibleName('重新读取',{timeout:8000});
  await expect(chat.locator('[data-state=unread]')).toContainText('状态待读取');
  await expect(chat.locator('[data-state=running],[data-queue-action=stop]')).toHaveCount(0);
  // Scratch composers remain editable for drafts. Admission is guarded separately.
  await expect(chat.locator('[data-cli-input]')).toHaveCount(0);
  await expect(chat.locator('[data-role=send]')).not.toBeVisible();
  await input.press('Enter');await expect(input).toHaveValue('终态后保留草稿');
  await expect(chat.locator('[data-final-part]')).toHaveCount(1);
  for(const width of [320,760]){
    await page.setViewportSize({width:width===320?320:1310,height:800});await page.emulateMedia({colorScheme:width===320?'light':'dark'});
    await again.hover();await again.focus();await expect(again).toBeFocused();await expect(again).toBeInViewport();
    const size=await chat.locator('[data-chat-view]').evaluate(e=>[e.clientWidth,e.scrollWidth-e.clientWidth]);
    expect(size).toEqual([width,0]);console.log('Z12 reread',info.project.name,size);
    if(info.project.name==='chromium')await page.screenshot({path:info.outputPath(`reread-${width}.png`)});
  }
  expect(await reads()).toBe(4);await again.press('Enter');await expect(again).toHaveCount(0);
  await expect(chat.locator('[data-cli-input]')).toHaveCount(1);
  await expect(input).toBeEditable();await expect(input).toHaveValue('终态后保留草稿');
  expect(await reads()).toBe(5);expect((await calls()).map(c=>c.command)).toEqual(['submit_execution','watch_execution']);
  expect(errors).toEqual([]);
});

test('Z12 late terminal read is fenced by a new generation and its permission',async({page})=>{
  const {input,chat,calls,errors,reads,again,push}=await completedRead(page,{failures:1,hold:true});
  await expect.poll(()=>page.evaluate(()=>!!Reflect.get(window,'probe').releaseRead)).toBe(true);
  await page.evaluate(()=>Reflect.get(window,'probe').rotate());
  await expect.poll(async()=> (await calls()).filter(c=>c.command==='watch_execution').at(-1)?.args.execution.generation).toBe(4);
  await push({type:'permission',requestId:'actual',name:'Read',input:{path:'新代请求'}});
  const dialog=chat.locator('.ask-modal');await expect(dialog).toContainText('新代请求');
  await page.evaluate(()=>{const probe=Reflect.get(window,'probe');probe.releaseRead();probe.late();});
  await expect(dialog).toContainText('新代请求');await expect(dialog).not.toContainText('旧代授权');
  await expect(again).toHaveCount(0);expect(await reads()).toBe(2);
  await expect(input).toHaveValue('终态后保留草稿');
  expect((await calls()).map(c=>c.command)).toEqual(['submit_execution','watch_execution','watch_execution']);
  await dialog.getByText('拒绝',{exact:true}).click();await dialog.locator('.ask-modal__btn--primary').click();
  await expect.poll(async()=>(await calls()).filter(c=>c.command==='answer_execution').map(c=>c.args.requestId)).toEqual(['actual']);
  expect(errors).toEqual([]);
});

test('Z12 manual reread coalesces duplicate clicks and cannot unlock a failed process',async({page})=>{
  const {input,chat,calls,errors,reads,again}=await completedRead(page,{failures:4,hold:true});
  await expect(again).toBeVisible({timeout:8000});expect(await reads()).toBe(4);
  await page.evaluate(()=>{Reflect.get(window,'probe').failed=true;});
  await expect(page.locator('.retry')).toBeVisible();
  await again.evaluate((button:HTMLButtonElement)=>{button.click();button.click();});
  await expect.poll(()=>page.evaluate(()=>!!Reflect.get(window,'probe').releaseRead)).toBe(true);
  expect(await reads()).toBe(5);await page.evaluate(()=>Reflect.get(window,'probe').releaseRead());
  await expect(chat.locator('.task-queue li')).toHaveCount(0);
  await expect(chat.locator('[data-cli-input]')).toHaveCount(0);await expect(again).toHaveCount(0);
  await expect(input).toHaveValue('终态后保留草稿');expect(await reads()).toBe(5);
  expect((await calls()).map(c=>c.command)).toEqual(['submit_execution','watch_execution']);expect(errors).toEqual([]);
});

test('Z12 unproven reread cannot unlock and a late answer cannot replace another area',async({page})=>{
  const {input,chat,calls,errors,reads,again}=await completedRead(page,{failures:1,missing:true});
  await expect(again).toBeVisible({timeout:8000});expect(await reads()).toBe(4);
  await expect(chat.locator('[data-cli-input]')).toHaveCount(0);await expect(chat.locator('[data-role=send]')).not.toBeVisible();
  await input.press('Enter');await expect(input).toHaveValue('终态后保留草稿');
  await page.evaluate(()=>Object.assign(Reflect.get(window,'probe').afterTerminal,{missing:false,hold:true}));
  await again.click();await expect.poll(()=>page.evaluate(()=>!!Reflect.get(window,'probe').releaseRead)).toBe(true);
  await page.locator('[data-area=parallel]').click();await expect(chat.locator('[data-role=assistant]')).toHaveCount(0);
  await page.evaluate(()=>Reflect.get(window,'probe').releaseRead());await expect(again).toHaveCount(0);
  await expect(chat.locator('[data-role=assistant]')).toHaveCount(0);expect(await reads()).toBe(5);
  expect((await calls()).map(c=>c.command)).toEqual(['submit_execution','watch_execution']);expect(errors).toEqual([]);
});

test('task process: visible thinking opens while it runs, then folds and survives a remount', async ({page},info)=>{
  const {chat,submit,push,calls,errors}=await desktop(page,'zh-cn');
  await page.evaluate(()=>{Reflect.get(window,'probe').structured=true;});
  await submit();
  const reply=chat.locator('[data-id^="cli-reply-"]'), panels=reply.locator('.thinking-disclosure__panel'), open=(n:number)=>panels.nth(n).evaluate(e=>(e as HTMLDetailsElement).open);
  const owner=await page.evaluate(()=>Reflect.get(window,'probe').owner.executionId);
  const request=(id:string,ordinal:number)=>push({type:'request',modelRequestId:id,request:{executionId:owner,modelRequestId:id,ordinal,origin:'main',state:'open',usageRevision:0}});
  await request('req1',0);
  await push({type:'thinking',segment:0,modelRequestId:'req1',delta:'先看目录结构，'});
  await expect(panels).toHaveCount(1); await expect(panels.first()).toContainText('正在思考…'); expect(await open(0)).toBe(true);
  // A growing block stays the same element, so scrolling and selecting in it are not disturbed.
  await panels.first().evaluate(e=>{(e as any).kept=true;});
  await push({type:'thinking',segment:0,modelRequestId:'req1',delta:'再决定方案。\n'+'长内容'.repeat(80)});
  await expect(panels.first()).toContainText('先看目录结构，再决定方案。');
  expect(await panels.first().evaluate(e=>(e as any).kept)).toBe(true);
  await page.screenshot({path:info.outputPath('thinking-live.png')});
  await push({type:'tool',segment:1,id:'cmd',name:'Bash',input:{command:'ls'},modelRequestId:'req1'});
  await expect.poll(()=>open(0)).toBe(false); await expect(panels.first()).toContainText('思考过程');
  await push({type:'toolResult',segment:1,id:'cmd',failed:false,content:'ok',modelRequestId:'req1'});
  await request('req2',1);
  await push({type:'thinking',segment:2,modelRequestId:'req2',delta:'第二段思考'});
  await expect(panels).toHaveCount(2); await expect.poll(()=>open(1)).toBe(true); expect(await open(0)).toBe(false);
  // One block is opened by hand. It stays open, the others follow their own state.
  await panels.first().locator('summary').click();
  await push({type:'text',segment:3,modelRequestId:'req2',delta:'最终答案'});
  await expect.poll(()=>open(1)).toBe(false); expect(await open(0)).toBe(true);
  // Thinking keeps its place before the call that followed it.
  expect(await reply.locator('.thinking-disclosure__anchor, .task-tool').evaluateAll(all=>all.map(e=>e.className.split(' ')[0]))).toEqual(['thinking-disclosure__anchor','task-tool','thinking-disclosure__anchor']);
  await page.setViewportSize({width:420,height:900}); await page.emulateMedia({colorScheme:'light'});
  expect(await panels.first().evaluate(e=>e.scrollWidth-e.clientWidth)).toBeLessThanOrEqual(1);
  await page.screenshot({path:info.outputPath('thinking-narrow.png')});
  await page.setViewportSize({width:1120,height:740}); await page.emulateMedia({colorScheme:'dark'});
  await push({type:'finalParts',segments:[3]}); await push({type:'taskState',phase:'succeeded',elapsedMs:73000}); await push({type:'terminal',outcome:'succeeded'});
  const answer=reply.locator('.task-answer'), toggle=reply.locator('.task-process__toggle');
  await expect(answer).toContainText('最终答案'); await expect(answer).not.toContainText('思考');
  await reply.locator('.task-final-copy').click();
  await expect.poll(()=>page.evaluate(()=>Reflect.get(window,'probe').copied)).toBe('最终答案');
  await page.locator('[data-area=parallel]').click(); await expect(reply).toHaveCount(0);
  await page.locator('[data-area=main]').click(); await expect(answer).toContainText('最终答案');
  await toggle.click(); await expect(panels).toHaveCount(2);
  expect(await open(1)).toBe(false); await panels.nth(1).locator('summary').click();
  await expect(panels.nth(1)).toContainText('第二段思考'); await expect(panels.first()).toContainText('思考过程');
  await page.screenshot({path:info.outputPath('thinking-restored.png')});
  expect((await calls()).filter(c=>c.command==='submit_execution')).toHaveLength(1); expect(errors).toEqual([]);
});
