import {expect,test} from '@playwright/test';
import {desktop} from './executionDesktop';
import {languages} from '../../src/i18n/index.ts';

for(const postCommitError of [false,true])test(`Z15 review persisted; postCommitError=${postCommitError}`,async({page},info)=>{
  const {chat,submit,push,calls,errors}=await desktop(page);
  await page.evaluate(postCommitError=>{Object.assign(Reflect.get(window,'probe'),{gap:true,structured:true,loss:true,misses:0,postCommitError})},postCommitError);
  await submit();await push({type:'text',segment:0,delta:'已保存的第一步'});
  await push({type:'taskState',phase:'betweenSteps'});await push({type:'terminal',outcome:'succeeded'});
  await expect.poll(async()=>(await calls()).filter(c=>c.command==='watch_execution').length).toBe(2);
  await push({type:'text',segment:0,delta:'仅实时片段'});await push({type:'taskState',phase:'review'});await push({type:'terminal',outcome:'unknown'});
  const retry=chat.locator('[data-queue-action=retry-step]');await retry.click();await expect(retry).toHaveCount(0);
  await expect(chat.locator('[data-role=flow-status]')).toContainText('1/3');
  await expect.poll(()=>page.evaluate(()=>!!Reflect.get(window,'probe').reviewed)).toBe(true);
  await chat.locator('[data-queue-action=pause]').click();
  const cont=chat.locator('[data-role=task-restore-continue]'),clear=chat.locator('[data-role=task-restore-clear]');
  await expect(chat.locator('[data-role=task-restore]')).toBeVisible();
  const allowed=async(el:any)=>(await el.isVisible())&&(await el.isEnabled());
  const facts={postCommitError,cliInput:await chat.locator('[data-cli-input]').count(),canContinue:await allowed(cont),canClear:await allowed(clear),changes:(await calls()).filter(c=>c.command==='change_queue').length,errors:errors.length};
  if (postCommitError && info.project.name==='chromium') await page.screenshot({path:info.outputPath('review-recovered.png')});
  console.log('Prepack review', info.project.name,JSON.stringify(facts));
  expect(facts).toMatchObject({cliInput:1,canContinue:true,canClear:true,changes:1,errors:0});
});

for (const error of ['before','missing','foreign','failed']) test(`Z15 decision evidence: ${error}`,async({page},info)=>{
  const {chat,submit,push,calls,input,errors}=await desktop(page);
  await page.evaluate(error=>{Object.assign(Reflect.get(window,'probe'),{structured:true,gap:true,loss:true,misses:0,
    preCommitError:error==='before',postCommitError:true,noDecision:error==='missing',badDecision:error==='foreign'?{generation:77}:undefined});},error);
  await submit();await input.fill('核对时保留');await push({type:'text',segment:0,delta:'已保存'});
  await push({type:'taskState',phase:'betweenSteps'});await push({type:'terminal',outcome:'succeeded'});
  await expect.poll(async()=>(await calls()).filter(c=>c.command==='watch_execution').length).toBe(2);
  await push({type:'taskState',phase:'review'});await push({type:'terminal',outcome:'unknown'});
  const retry=chat.locator('[data-queue-action=retry-step]'), read=chat.locator('[data-queue-action=reconnect]');
  await expect(retry).toBeVisible();
  if (error==='failed') {
    await page.evaluate(()=>{Reflect.get(window,'probe').failed=true;});
    // A committed unknown still has a review action; ordinary process retry
    // is hidden until review. A failed hold is tested separately below.
    await expect(page.getByText(/CLI 启动失败/).first()).toBeVisible();
    await expect(page.locator('.retry')).toHaveCount(0);
  }
  await retry.evaluate((b:HTMLButtonElement)=>{b.click();b.click();});
  await expect.poll(async()=>(await calls()).filter(c=>c.command==='change_queue').length).toBe(1);
  if (error==='before') await expect(retry).toBeVisible();
  else if(error==='failed') await expect(retry).toHaveCount(0);
  else {
    await expect(read).toHaveAccessibleName('重新读取',{timeout:8000});
    await expect(chat.locator('[data-cli-input]')).toHaveCount(0);
    await page.evaluate(()=>Object.assign(Reflect.get(window,'probe'),{badDecision:undefined,noDecision:false}));
    await read.click();await expect(read).toHaveCount(0);await expect(retry).toHaveCount(0);
    await expect(chat.locator('[data-cli-input]')).toHaveCount(1);
  }
  if (error==='before'||error==='failed') await expect(chat.locator('[data-cli-input]')).toHaveCount(0);
  await expect(input).toHaveValue('核对时保留');expect((await calls()).filter(c=>c.command!=='watch_execution').map(c=>c.command)).toEqual(['submit_execution','change_queue']);
  console.log('Z15 guard',info.project.name,error,'mutations=1 replay=0');expect(errors).toEqual([]);
});

for(const lost of [false,true]) for(const readFault of [false,true])
  test(`Z16 E1 handoff lost=${lost} readFault=${readFault} and E2 held; same revision phase`,async({page},info)=>{
  const {chat,input,send,push,calls,errors}=await desktop(page);
  await page.evaluate(({lost,readFault})=>{Object.assign(Reflect.get(window,'probe'),{structured:true,successor:'verified',gap:true,loss:true,misses:lost?20:0,readFault,postCommitError:lost});},{lost,readFault});
  await input.fill('@llsccai-task 故障交接');await send.click();
  await expect.poll(async()=> (await calls()).filter(c=>c.command==='watch_execution').length).toBeGreaterThan(0);
  if(lost) await expect.poll(()=>page.evaluate(()=>Reflect.get(window,'probe').observed)).toBe(true);
  await push({type:'text',segment:0,delta:'已保存的第一步'});await push({type:'taskState',phase:'betweenSteps'});await push({type:'terminal',outcome:'succeeded'});
  const retry=chat.locator('[data-queue-action=retry-step]'),reply=chat.locator('[data-role=assistant]');await expect(retry).toHaveCount(1);
  const read=()=>reply.evaluate(el=>[el.getAttribute('data-task-phase'),el.getAttribute('data-pending')]);
  const held=await read();
  if(!lost && readFault) await page.screenshot({path:info.outputPath('successor-review.png')});
  await retry.click();await expect(retry).toHaveCount(0);await expect(chat.locator('[data-role=flow-status]')).toContainText('1/3');const after=await read();
  if(!lost && readFault) await page.screenshot({path:info.outputPath('successor-paused.png')});
  await expect(reply).toContainText('已保存的第一步');
  await expect(chat.locator('[data-role=flow-countdown],[data-final-part]')).toHaveCount(0);
  const facts={held,after,readFaults:await page.evaluate(()=>Reflect.get(window,'probe').readErrors??0),changes:(await calls()).filter(c=>c.command==='change_queue').length,errors:errors.length};
  console.log('Prepack same turn',info.project.name,JSON.stringify(facts));
  expect(facts).toEqual({held:['review','false'],after:['paused','false'],readFaults:Number(readFault),changes:1,errors:0});
});

test('Z16 reviewed gap followed by a saved E3, clear and remount',async({page},info)=>{
  const {chat,submit,push,calls,errors,input}=await desktop(page);
  await page.evaluate(()=>{Object.assign(Reflect.get(window,'probe'),{gap:true,structured:true,loss:true,misses:0,middle:true});});
  await submit();await push({type:'text',segment:0,delta:'已保存的第一步'});await push({type:'taskState',phase:'betweenSteps'});await push({type:'terminal',outcome:'succeeded'});
  const watches=async()=>(await calls()).filter(c=>c.command==='watch_execution').length;
  await expect.poll(watches).toBe(2);await push({type:'text',segment:0,delta:'仅实时片段'});
  const reply=chat.locator('[data-role=assistant]');await expect(reply).toContainText('仅实时片段');await push({type:'taskState',phase:'review'});await push({type:'terminal',outcome:'unknown'});
  await chat.locator('[data-queue-action=retry-step]').click();const open=chat.locator('[data-queue-action=pause]');await open.click();await chat.locator('[data-role=task-restore-continue]').click();
  await expect(input).toHaveValue(/@llsccai-continue/);await input.press('Enter');await expect.poll(watches).toBe(3);
  await push({type:'text',segment:0,delta:'第三步已保存'});await push({type:'taskState',phase:'paused'});await push({type:'terminal',outcome:'succeeded'});
  await expect(reply).toContainText('第三步已保存');await expect(reply).toHaveAttribute('data-task-revision','3999999');
  await open.click();await chat.locator('[data-role=task-restore-clear]').click();await expect(chat.locator('[data-role=task-flow-todo-panel]')).toHaveCount(0);
  await expect.poll(()=>page.evaluate(()=>!!Reflect.get(window,'probe').cleared)).toBe(true);
  const read=()=>reply.evaluate(el=>({phase:el.getAttribute('data-task-phase'),aliases:el.getAttribute('data-execution-aliases')?.split(' ').length,liveOnly:el.textContent?.includes('仅实时片段'),saved:el.textContent?.includes('第三步已保存')}));
  await expect(reply).toHaveAttribute('data-pending','false');
  await expect(chat.locator('[data-role=flow-countdown],[data-final-part]')).toHaveCount(0);
  await expect(reply).toContainText('已保存的第一步');
  await page.screenshot({path:info.outputPath('middle-cleared.png')});
  const before=await read();await page.locator('[data-area=parallel]').click();await expect(reply).toHaveCount(0);await page.locator('[data-area=main]').click();await expect(reply).toContainText('第三步已保存');const after=await read();
  console.log('Prepack middle',info.project.name,JSON.stringify({before,after,errors:errors.length}));
  expect(after).toEqual({phase:'cleared',aliases:2,liveOnly:false,saved:true});expect(before).toEqual(after);
});

for (const mode of ['reviewSync','checkpointSync']) test(`Z18 ${mode} retries only the original barrier`,async({page},info)=>{
  const {chat,submit,input,calls,push,errors}=await desktop(page);
  await page.evaluate(mode=>Object.assign(Reflect.get(window,'probe'),{structured:true,gap:true,loss:true,misses:0,[mode]:true,retryFails:true}),mode);
  await submit();await input.fill('恢复期间保留');await push({type:'text',segment:0,delta:'已保存的检查点'});
  if(mode==='reviewSync') {
    await push({type:'taskState',phase:'betweenSteps'});await push({type:'terminal',outcome:'succeeded'});
    await expect.poll(async()=>(await calls()).filter(c=>c.command==='watch_execution').length).toBe(2);
    await push({type:'taskState',phase:'review'});await push({type:'terminal',outcome:'unknown'});
    await chat.locator('[data-queue-action=retry-step]').click();
  } else {
    await page.evaluate(()=>Object.assign(Reflect.get(window,'probe'),{failed:true,unconfirmed:true}));
    await push({type:'terminal',outcome:'unknown'});
  }
  const retry=page.locator('.area-row .retry');
  const enabled=chat.locator('[data-cli-input]');
  await expect(retry).toHaveCount(1);await expect(enabled).toHaveCount(0);
  await retry.hover();await retry.focus();await retry.press('Enter');
  await expect.poll(async()=>(await calls()).filter(c=>c.command==='retry_runtime').length).toBe(1);
  await expect(enabled).toHaveCount(0);await expect(input).toHaveValue('恢复期间保留');
  await retry.click();await expect(retry).toHaveCount(0);await expect(enabled).toHaveCount(1);
  await expect(chat.locator('[data-role=flow-countdown],[data-queue-action=retry-step]')).toHaveCount(0);
  if(mode==='reviewSync') {
    await expect(chat.locator('[data-role=assistant]')).toHaveAttribute('data-task-phase','paused');
  }
  if(mode==='checkpointSync') {
    const row=chat.locator('[data-role=assistant]');
    await expect(row).toHaveAttribute('data-task-phase','paused');
    await expect(row).toHaveAttribute('data-pending','false');
    await expect(row).toContainText('已保存的检查点');
  }
  await page.setViewportSize({width:320,height:800});
  await expect(page.locator('.workspace-shell[data-left=false][data-right=false]')).toBeVisible();
  await expect.poll(()=>page.locator('iframe').evaluate(el=>el.clientWidth)).toBe(320);
  await chat.locator('[data-queue-action=pause]').click();
  const cont=chat.locator('[data-role=task-restore-continue]');
  await expect(cont).toBeVisible();await expect(cont).toBeEnabled();await cont.hover();
  await expect(cont).toBeInViewport({ratio:1});
  const overflow=await chat.locator('[data-role=task-restore]').evaluate(el=>el.scrollWidth-el.clientWidth);
  expect(overflow).toBeLessThanOrEqual(1);
  await page.screenshot({path:info.outputPath(`z18-${mode}.png`)});
  await chat.locator('[data-role=task-restore-dismiss]').click();await expect(input).toHaveValue('恢复期间保留');
  const ops=(await calls()).filter(c=>c.command!=='watch_execution').map(c=>c.command);
  expect(ops).toEqual(['submit_execution',...(mode==='reviewSync'?['change_queue']:[]),'retry_runtime','retry_runtime']);
  const reads=await page.evaluate(()=>Reflect.get(window,'probe').loads);
  console.log('Z18',mode,info.project.name,'loads',reads,'overflow',overflow,'actions',ops.join(','));expect(errors).toEqual([]);
});

for (const mode of ['reviewSync','checkpointSync']) test(`Z18 ${mode} remount before confirming the barrier`,async({page},info)=>{
  const {chat,submit,input,calls,push,errors}=await desktop(page);
  await page.evaluate(mode=>Object.assign(Reflect.get(window,'probe'),{structured:true,gap:true,loss:true,misses:0,[mode]:true}),mode);
  await submit();await input.fill('跨区恢复保留');await push({type:'text',segment:0,delta:'已保存的检查点'});
  if (mode==='reviewSync') {
    await push({type:'taskState',phase:'betweenSteps'});await push({type:'terminal',outcome:'succeeded'});
    await expect.poll(async()=>(await calls()).filter(c=>c.command==='watch_execution').length).toBe(2);
    await push({type:'taskState',phase:'review'});await push({type:'terminal',outcome:'unknown'});
    await chat.locator('[data-queue-action=retry-step]').click();
  } else {
    await page.evaluate(()=>Object.assign(Reflect.get(window,'probe'),{failed:true,unconfirmed:true}));
    await push({type:'terminal',outcome:'unknown'});
  }
  const retry=page.locator('.area-row .retry');await expect(retry).toHaveCount(1);
  await page.locator('[data-area=parallel]').click();await expect(input).toHaveValue('');
  await page.locator('[data-area=main]').click();await expect(input).toHaveValue('跨区恢复保留');
  const enabled=chat.locator('[data-cli-input]');await expect(enabled).toHaveCount(0);
  const loads=()=>page.evaluate(()=>Reflect.get(window,'probe').loads);
  const before=await loads();await retry.click();await expect(retry).toHaveCount(0);
  await expect.poll(loads).toBeGreaterThan(before);await expect(enabled).toHaveCount(1);
  await expect(input).toHaveValue('跨区恢复保留');await chat.locator('[data-queue-action=pause]').click();
  await expect(chat.locator('[data-role=task-restore-continue]')).toBeEnabled();
  expect((await calls()).filter(c=>c.command!=='watch_execution').map(c=>c.command)).toEqual(['submit_execution',...(mode==='reviewSync'?['change_queue']:[]),'retry_runtime']);
  console.log('Z18 remount',mode,info.project.name,'read delta',(await loads())-before,'replay=0');expect(errors).toEqual([]);
});

for (const fault of ['oldOwner','wrongQueue','staleVersion']) test(`Z18 retired receipt cannot clear another hold: ${fault}`,async({page},info)=>{
  const {chat,submit,input,calls,push,errors}=await desktop(page);
  await page.evaluate(fault=>Object.assign(Reflect.get(window,'probe'),{structured:true,loss:true,misses:0,checkpointSync:true,
    badRetired:fault==='oldOwner'?{generation:1}:fault==='wrongQueue'?{queueId:crypto.randomUUID()}:{version:1}}),fault);
  await submit();await input.fill('保留草稿');await push({type:'text',segment:0,delta:'检查点'});
  await page.evaluate(()=>Object.assign(Reflect.get(window,'probe'),{failed:true,unconfirmed:true}));
  await push({type:'terminal',outcome:'unknown'});
  await page.locator('.area-row .retry').click();
  const read=chat.locator('[data-queue-action=reconnect]');
  await expect(read).toHaveAccessibleName('重新读取',{timeout:8000});
  await expect(chat.locator('[data-cli-input]')).toHaveCount(0);
  await expect(input).toHaveValue('保留草稿');
  const before=await page.evaluate(()=>Reflect.get(window,'probe').loads);
  await read.click();await expect.poll(()=>page.evaluate(()=>Reflect.get(window,'probe').loads)).toBe(before+1);
  await expect(chat.locator('[data-cli-input]')).toHaveCount(0);
  expect((await calls()).map(c=>c.command)).toEqual(['submit_execution','watch_execution','retry_runtime']);
  console.log('Z18 guard',fault,info.project.name,'loads',before+1,'replay=0');expect(errors).toEqual([]);
});

for (const action of ['stop','review']) test(`Z19 review elsewhere ${action}`,async({page},info)=>{
  const {chat,submit,push,input,calls,errors}=await desktop(page);
  await page.evaluate(()=>Object.assign(Reflect.get(window,'probe'),{loss:true,misses:0}));
  await submit();await input.fill('跨端保留');await push({type:'text',segment:0,delta:'原执行'});await push({type:'terminal',outcome:'unknown'});
  const enabled=chat.locator('[data-cli-input]');await expect(enabled).toHaveCount(0);
  await expect(chat.locator('[data-queue-action=pause]')).toBeVisible();
  await page.evaluate(action=>Reflect.get(window,'probe').elsewhere(action),action);
  await expect.poll(()=>page.evaluate(()=>!!Reflect.get(window,'probe').externalRead)).toBe(true);
  await page.evaluate(()=>Reflect.get(window,'probe').lateUnknown());
  const before=await enabled.count();await page.locator('[data-area=parallel]').click();await expect(input).toHaveValue('');
  await page.locator('[data-area=main]').click();await expect(input).toHaveValue('跨端保留');await expect(enabled).toHaveCount(1);
  expect((await calls()).map(c=>c.command)).toEqual(['submit_execution','watch_execution']);
  expect(await page.evaluate(()=>Reflect.get(window,'probe').externalChanges)).toBe(1);
  console.log('Z19 elsewhere',info.project.name,action,'before',before,'remount',1,'extra actions=0');expect(errors).toEqual([]);expect(before).toBe(1);
});

for (const fault of ['generation','queueId','chatArea','projectId','itemId','executionId','version','missing'])
  test(`Z19 external decision mismatch ${fault}`,async({page},info)=>{
    const {chat,submit,push,input,calls,errors}=await desktop(page);
    await page.evaluate(f=>Object.assign(Reflect.get(window,'probe'),{loss:true,misses:0,noDecision:f==='missing',
      badDecision:{[f]:f==='generation'||f==='version'?1:f==='chatArea'?'parallel':crypto.randomUUID()}}),fault);
    await submit();await input.fill('原草稿');await push({type:'terminal',outcome:'unknown'});
    await expect(chat.locator('[data-queue-action=hold]')).toBeVisible();
    await page.evaluate(()=>Reflect.get(window,'probe').elsewhere());
    const manual=chat.locator('[data-queue-action=reconnect]'),enabled=chat.locator('[data-cli-input]');
    await expect(manual).toHaveAccessibleName('重新读取',{timeout:10000});await expect(enabled).toHaveCount(0);
    const reads=()=>page.evaluate(()=>Reflect.get(window,'probe').externalRead);
    expect(await reads()).toBe(4);await page.evaluate(()=>Object.assign(Reflect.get(window,'probe'),{noDecision:false,badDecision:undefined}));
    await manual.click();await expect(enabled).toHaveCount(1);expect(await reads()).toBe(5);
    await expect(input).toHaveValue('原草稿');expect((await calls()).map(c=>c.command)).toEqual(['submit_execution','watch_execution']);
    console.log('Z19 guard',info.project.name,fault,'reads=4+1 replay=0');expect(errors).toEqual([]);
  });

for (const mode of ['readFault','newHold','nextRunning','barrier','failed'])
  test(`Z19 external decision and independent state ${mode}`,async({page},info)=>{
    const {chat,submit,push,input,calls,errors}=await desktop(page);
    await page.evaluate(()=>Object.assign(Reflect.get(window,'probe'),{loss:true,misses:0}));
    await submit();await input.fill('不丢草稿');await push({type:'terminal',outcome:'unknown'});
    const enabled=chat.locator('[data-cli-input]'),hold=chat.locator('[data-queue-action=hold]');
    await expect(hold).toBeVisible();
    await page.evaluate(mode=>{const p=Reflect.get(window,'probe');p[mode]=true;p.elsewhere();p.lateUnknown();},mode);
    if (mode==='barrier') {
      const retry=page.locator('.area-row .retry');await expect(retry).toBeVisible();await expect(enabled).toHaveCount(0);
      await page.locator('[data-area=parallel]').click();await expect(input).toHaveValue('');
      await page.locator('[data-area=main]').click();await expect(input).toHaveValue('不丢草稿');await expect(enabled).toHaveCount(0);
      await retry.click();await expect(enabled).toHaveCount(1);await expect(chat.locator('[data-queue-action=pause]')).toBeVisible();
    } else {
      await expect.poll(()=>page.evaluate(()=>Reflect.get(window,'probe').externalRead??0)).toBeGreaterThan(0);
      if(mode==='nextRunning') {
        await expect.poll(async()=>(await calls()).filter(c=>c.command==='watch_execution').length).toBe(2);
        await push({type:'permission',requestId:'new',name:'Read',input:{path:'新任务许可'}});
        await page.evaluate(()=>Reflect.get(window,'probe').lateUnknown());
        await expect(chat.locator('.ask-modal')).toContainText('新任务许可');
      } else {
        const count=mode==='readFault'?1:0;
        if(mode==='newHold') {await expect(hold).toBeVisible();await expect(chat.locator('.task-queue')).toContainText('新任务');}
        if(mode==='readFault') expect(await page.evaluate(()=>Reflect.get(window,'probe').readErrors)).toBe(1);
        await expect(enabled).toHaveCount(count);await page.locator('[data-area=parallel]').click();await expect(input).toHaveValue('');
        await page.locator('[data-area=main]').click();await expect(input).toHaveValue('不丢草稿');await expect(enabled).toHaveCount(count);
      }
    }
    await expect(input).toHaveValue('不丢草稿');
    expect((await calls()).filter(c=>c.command!=='watch_execution').map(c=>c.command)).toEqual(['submit_execution',...(mode==='barrier'?['retry_runtime']:[])]);
    const facts=await page.evaluate(()=>{const p=Reflect.get(window,'probe');return {changes:p.externalChanges,reads:p.externalRead,version:p.version()};});
    expect(facts.changes).toBe(1);console.log('Z19 external',info.project.name,mode,JSON.stringify(facts));expect(errors).toEqual([]);
  });

for(const seen of [true,false])for(const saved of [true,false])for(const lost of [true,false])for(const fault of [true,false])
  test(`Z19 phase seen=${seen} saved=${saved} lost=${lost} readError=${fault}`,async({page},info)=>{
    const {chat,submit,push,calls,errors,input}=await desktop(page);
    await page.evaluate(({seen,saved,lost})=>Object.assign(Reflect.get(window,'probe'),{structured:true,gap:true,loss:true,misses:0,
      successor:seen?undefined:'verified',saveHeld:saved,postCommitError:lost}),{seen,saved,lost});
    await submit();await input.fill('保留选区');await push({type:'text',segment:0,delta:'已存 E1'});
    await push({type:'taskState',phase:'betweenSteps'});await push({type:'terminal',outcome:'succeeded'});
    if(seen) {
      await expect.poll(async()=>(await calls()).filter(c=>c.command==='watch_execution').length).toBe(2);
      await push({type:'text',segment:0,delta:'第二轮正文'});await push({type:'taskState',phase:'review'});await push({type:'terminal',outcome:'unknown'});
    }
    const row=chat.locator('[data-role=assistant]'),review=chat.locator('[data-queue-action=retry-step]');
    const check=async(phase:string,visible:boolean)=>{
      await expect(row).toHaveAttribute('data-task-phase',phase);await expect(row).toHaveAttribute('data-pending','false');
      await expect(row).toHaveAttribute('data-task-revision',visible?'2999999':'1999999');await expect(row).toContainText('已存 E1');
      if(visible)await expect(row).toContainText('第二轮正文');else await expect(row).not.toContainText('第二轮正文');
      await expect(chat.locator('[data-role=flow-countdown],[data-final-part],.task-final-copy')).toHaveCount(0);
    };
    await expect(review).toBeVisible();await check('review',seen||saved);
    await page.evaluate(f=>Reflect.get(window,'probe').readFault=f,fault);await review.click();
    await expect(review).toHaveCount(0,{timeout:9000});await check('paused',seen||saved);
    await page.locator('[data-area=parallel]').click();await expect(row).toHaveCount(0);await page.locator('[data-area=main]').click();
    await check('paused',saved);await expect(input).toHaveValue('保留选区');await expect(review).toHaveCount(0);
    const reads=await page.evaluate(()=>{const p=Reflect.get(window,'probe');return [p.loads,p.readErrors??0];});
    expect(reads[1]).toBe(Number(fault));expect((await calls()).filter(c=>c.command!=='watch_execution').map(c=>c.args.change?.action??c.command)).toEqual(['submit_execution','retryStep']);
    console.log('Z19 phase',info.project.name,JSON.stringify({seen,saved,lost,fault,reads}));expect(errors).toEqual([]);
  });

for(const lang of Object.keys(languages)) test(`Z19 review controls and recovery dialog ${lang}`,async({page},info)=>{
  test.setTimeout(60000);
  const {chat,submit,input,push,calls,errors}=await desktop(page,lang);
  await page.evaluate(()=>Object.assign(Reflect.get(window,'probe'),{gap:true,structured:true,loss:true,misses:0}));
  await submit();await input.fill('跨端草稿');await push({type:'text',segment:0,delta:'E1'});
  await push({type:'taskState',phase:'betweenSteps'});await push({type:'terminal',outcome:'succeeded'});
  await expect.poll(async()=>(await calls()).filter(c=>c.command==='watch_execution').length).toBe(2);
  await push({type:'permission',requestId:'review',name:'Read',input:{path:'sample.ts'}});
  await expect(chat.locator('.ask-modal')).toBeVisible();await push({type:'closed',requestId:'review',resolution:'expired'});
  await expect(chat.locator('.ask-modal')).toHaveCount(0);
  await push({type:'text',segment:0,delta:'E2'});await push({type:'relayIssue',code:'ZC_TOOL_UNAVAILABLE'});
  await push({type:'taskState',phase:'review'});await push({type:'terminal',outcome:'unknown'});
  const retry=chat.locator('[data-queue-action=retry-step]'), open=chat.locator('[data-queue-action=pause]'),hold=chat.locator('[data-queue-action=hold]');
  const row=chat.locator('[data-role=assistant]'), dialog=chat.locator('[data-role=task-restore]');
  const cont=chat.locator('[data-role=task-restore-continue]');
  let overflow=0;
  for (const phase of ['review','paused']) {
    await expect(row).toHaveAttribute('data-task-phase',phase);await expect(row).toHaveAttribute('data-task-revision','2999999');
    await expect(chat.locator('[data-role=flow-countdown],[data-final-part]')).toHaveCount(0);
    for(const width of [760,320])for(const theme of ['light','dark'] as const){
      await page.setViewportSize({width:width===320?320:1310,height:880});await page.emulateMedia({colorScheme:theme});
      await expect(chat.locator('html')).toHaveAttribute('lang',lang);await expect(chat.locator('html')).toHaveAttribute('data-theme',theme);
      await expect.poll(()=>chat.locator('[data-chat-view]').evaluate(el=>el.clientWidth)).toBe(width);
      for(const button of phase==='review'?[open,retry,hold]:[open]) {
        await expect(button).toBeInViewport({ratio:1});await expect(button).toHaveAccessibleName(/.+/);
      }
      if(phase==='review') {
        const mod=info.project.name==='webkit'?'Alt+':'';
        await retry.hover();await open.focus();await page.keyboard.press(mod+'Tab');await expect(retry).toBeFocused();
        await page.keyboard.press('Shift+'+mod+'Tab');await expect(open).toBeFocused();
      } else {
        await expect(retry).toHaveCount(0);await open.focus();await open.press('Enter');
        await expect(dialog).toBeVisible();await cont.hover();await expect(cont).toBeEnabled();await expect(cont).toBeInViewport({ratio:1});
        await expect(cont).toHaveAccessibleName(/.+/);
      }
      const diff=await chat.locator('[data-chat-view],.task-queue,.task-queue__bar,.task-queue__actions,.task-notice,[data-role=task-flow-todo-panel],[data-role=task-restore][open]').evaluateAll(els=>Math.max(...els.map(el=>el.scrollWidth-el.clientWidth)));
      overflow=Math.max(overflow,diff);expect(overflow).toBeLessThanOrEqual(1);
      if((lang==='de'&&width===320&&theme==='light')||(lang==='zh-cn'&&width===760&&theme==='dark'))
        await page.screenshot({path:info.outputPath(`${lang}-${phase}.png`)});
      if(phase==='paused') {await page.keyboard.press('Escape');await expect(dialog).not.toBeVisible();await expect(open).toBeFocused();}
      await expect(input).toHaveValue('跨端草稿');
    }
    if(phase==='review')await retry.press('Space');
  }
  expect((await calls()).filter(c=>c.command!=='watch_execution').map(c=>c.args.change?.action??c.command)).toEqual(['submit_execution','retryStep']);
  console.log('Z19 controls',info.project.name,lang,'cases=4',`overflow=${overflow}`);expect(errors).toEqual([]);
});

test('Z19 live-only E2 reviewed',async({page},info)=>{
  const {chat,submit,push,calls,errors}=await desktop(page);
  await page.evaluate(()=>Object.assign(Reflect.get(window,'probe'),{gap:true,structured:true,loss:true,misses:0}));
  await submit();await push({type:'text',segment:0,delta:'已保存的第一步'});
  await push({type:'taskState',phase:'betweenSteps'});await push({type:'terminal',outcome:'succeeded'});
  await expect.poll(async()=>(await calls()).filter(c=>c.command==='watch_execution').length).toBe(2);
  await push({type:'text',segment:0,delta:'仅实时片段'});await push({type:'taskState',phase:'review'});await push({type:'terminal',outcome:'unknown'});
  const row=chat.locator('[data-role=assistant]');await expect(row).toHaveAttribute('data-task-phase','review');
  const retry=chat.locator('[data-queue-action=retry-step]');await retry.click();await expect(retry).toHaveCount(0);
  await expect(chat.locator('[data-role=flow-status]')).toContainText('1/3');
  console.log('Z19 E2',info.project.name,await row.getAttribute('data-task-phase'),await row.getAttribute('data-task-revision'));
  await page.screenshot({path:info.outputPath('live-only.png')});
  await expect(row).toHaveAttribute('data-task-phase','paused');await expect(row).toHaveAttribute('data-pending','false');
  await expect(row).toHaveAttribute('data-task-revision','2999999');await expect(row).toContainText('仅实时片段');expect(errors).toEqual([]);
});

test('Z19 F39 x F40 review, remount, review again and clear',async({page},info)=>{
  const {chat,submit,input,push,calls,errors}=await desktop(page);
  await page.evaluate(()=>Object.assign(Reflect.get(window,'probe'),{structured:true,gap:true,loss:true,misses:0,middle:true,tailGap:true}));
  await submit();await push({type:'text',segment:0,delta:'已保存的第一步'});
  await push({type:'taskState',phase:'betweenSteps'});await push({type:'terminal',outcome:'succeeded'});
  const row=chat.locator('[data-role=assistant]'),open=chat.locator('[data-queue-action=pause]');
  const remount=async()=>{
    await page.locator('[data-area=parallel]').click();await expect(row).toHaveCount(0);
    await page.locator('[data-area=main]').click();await expect(row).toContainText('已保存的第一步');
  };
  for(const n of [2,3]) {
    await expect.poll(async()=>(await calls()).filter(c=>c.command==='watch_execution').length).toBe(n);
    await push({type:'text',segment:0,delta:`临时第 ${n} 轮`});await push({type:'taskState',phase:'review'});await push({type:'terminal',outcome:'unknown'});
    await expect(row).toHaveAttribute('data-task-phase','review');await chat.locator('[data-queue-action=retry-step]').click();
    await expect(row).toHaveAttribute('data-task-phase','paused');await expect(row).toHaveAttribute('data-task-revision',`${n}999999`);
    await expect(row).toContainText(`临时第 ${n} 轮`);await expect(row).toHaveAttribute('data-pending','false');
    await expect(chat.locator('[data-role=flow-countdown],[data-queue-action=retry-step],[data-final-part],.task-final-copy')).toHaveCount(0);
    expect((await row.getAttribute('data-execution-aliases'))?.split(' ')).toHaveLength(2);
    if(n===2){
      await remount();await expect(row).toHaveAttribute('data-task-phase','paused');await expect(row).not.toContainText('临时');
      await open.click();await chat.locator('[data-role=task-restore-continue]').click();await expect(input).toHaveValue(/@llsccai-continue/);await input.press('Enter');
    }
  }
  await expect(row).not.toContainText('临时第 2 轮');await page.screenshot({path:info.outputPath('third.png')});
  await open.click();await chat.locator('[data-role=task-restore-clear]').press('Enter');
  for(const mounted of [true,false]) {
    if(!mounted)await remount();
    await expect(row).toHaveAttribute('data-task-phase','cleared');await expect(row).toHaveAttribute('data-task-revision','4000000');
    await expect(row).toHaveAttribute('data-pending','false');await expect(row).not.toContainText('临时');await expect(row).toContainText('已保存的第一步');
    await expect(row).toHaveAttribute('data-execution-aliases',await page.evaluate(()=>Reflect.get(window,'probe').owner.executionId));
    await expect(chat.locator('[data-role=flow-countdown],[data-queue-action=retry-step],[data-final-part],.task-final-copy')).toHaveCount(0);
    if(mounted)await page.screenshot({path:info.outputPath('tail-cleared.png')});
  }
  expect((await calls()).filter(c=>c.command!=='watch_execution').map(c=>c.args.change?.action??c.command)).toEqual(['submit_execution','retryStep','resumeFlow','retryStep','clearFlow']);
  console.log('Z19 tail chain',info.project.name,'loads',await page.evaluate(()=>Reflect.get(window,'probe').loads));expect(errors).toEqual([]);
});

test('Z15 unconfirmed settlement exposes only the original runtime retry',async({page},info)=>{
  const {chat,submit,input,calls,push,errors}=await desktop(page);
  await page.evaluate(()=>Object.assign(Reflect.get(window,'probe'),{structured:true,gap:true,loss:true,misses:0}));
  await submit();await input.fill('故障期间保留');await push({type:'text',segment:0,delta:'检查点'});
  await push({type:'taskState',phase:'betweenSteps'});await push({type:'terminal',outcome:'succeeded'});
  await expect.poll(async()=>(await calls()).filter(c=>c.command==='watch_execution').length).toBe(2);
  await page.evaluate(()=>Object.assign(Reflect.get(window,'probe'),{failed:true,unconfirmed:true}));
  await push({type:'taskState',phase:'review'});await push({type:'terminal',outcome:'unknown'});
  const retry=page.locator('.area-row .retry');await expect(retry).toHaveCount(1);await retry.hover();await retry.focus();await expect(retry).toBeFocused();
  await expect(chat.locator('[data-cli-input]')).toHaveCount(0);
  if(info.project.name==='chromium')await page.screenshot({path:info.outputPath('runtime-retry.png')});
  await retry.press('Enter');await expect(retry).toHaveCount(0);await expect(chat.locator('[data-queue-action=retry-step]')).toHaveCount(1);
  await expect(input).toHaveValue('故障期间保留');await expect(chat.locator('[data-cli-input]')).toHaveCount(0);
  expect((await calls()).filter(c=>c.command!=='watch_execution').map(c=>c.command)).toEqual(['submit_execution','retry_runtime']);expect(errors).toEqual([]);
});
