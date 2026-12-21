import {test,expect,type Page} from '@playwright/test';
import {desktopQueue} from './desktopQueue';
import {observe,flowPage} from './flowAuthority';
import {languages} from '../../src/i18n/index.ts';
import {userReport} from './tickLinks';

test.use({serviceWorkers:'block',screenshot:'off'});
type Mode='manual'|'attachment'|'failed'|'restarted'|'miss'|'tail'|'settled'|'active'|'headWithTail'|'otherHead';
type Fault='timeout'|'reject'|'missing'|'wrong'|'none';
const draft='new draft\n`[a](docs/a.md` `example` https://example.com/'+ 'long-'.repeat(25);
const file='attachment-'.repeat(10)+'note.txt';

// Freeze each poll independently of its load and of the lookup result. Only
// the real desktop bridge and iframe can decide to issue a read or a write.
async function scenario(page:Page,mode:Mode,language='zh-cn',same=false) {
  const blocked=await observe(page);
  const ui=await desktopQueue(page,true,{language,contextGeneration:4});
  const {input,chat,action}=ui;
  await page.evaluate(({mode,same})=>{
    const api=Reflect.get(window,'__TAURI_INTERNALS__'),original=api.invoke.bind(api);
    const stats={submit:0,old:0,current:0,versions:[] as number[],reads:0,writes:0,watches:0,stale:0,late:0,retries:0,polls:0};
    const itemId=crypto.randomUUID(),otherId=crypto.randomUUID(),executionId=crypto.randomUUID(),resourceId=crypto.randomUUID();
    const gates=new Map<string,()=>void>();
    const wait=(name:string)=>new Promise<void>(done=>gates.set(name,()=>{gates.delete(name);done();}));
    const p={stats,gates,version:1,reported:1 as number|undefined,fail:false,fault:'none' as Fault,hold:'',removed:false};
    Reflect.set(window,'catchup',p);
    let saved:any;
    function state(){
      const {projectId,chatArea,queueId}=saved,generation=saved.generation+stats.retries;
      const active=stats.retries && mode==='active';
      return {projectId,chatArea,generation,conversationId:queueId,contextGeneration:4,executionReady:!p.fail,
        status:p.fail?'failed':active?'running':'idle',failure:p.fail?'exited':null,cwd:'/fixture',pid:p.fail?null:35,
        queueVersion:p.reported,execution:active?{projectId,chatArea,generation,executionId}:undefined};
    }
    const stale=():never=>{stats.stale++;throw 'STALE';};
    api.invoke=async(cmd:string,args:any)=>{
      if(cmd==='save_preferences')return;
      if(cmd==='submit_execution'){
        const {projectId,chatArea,queueId,generation,submissionId,draftRevision,attachments}=args.input;
        if(++stats.submit!==1||!submissionId||!Number.isSafeInteger(draftRevision)||attachments.length!==1||chatArea!=='main')return stale();
        saved={projectId,chatArea,queueId,generation,submissionId,draftRevision,itemId,version:2,kind:'saved',execution:null};
        await wait('submit');stats.late++;return saved;
      }
      if(!saved)return original(cmd,args);
      const s=state();
      if(cmd==='runtime_states'){stats.polls++;return [s];}
      if(cmd==='retry_runtime'){
        if(!p.fail||args.generation!==s.generation||args.chatArea!=='main'||args.projectId!==s.projectId)return stale();
        stats.retries++;p.fail=false;return state();
      }
      if(cmd==='load_area'&&args.chatArea==='main'){
        stats.reads++;
        const view=await original(cmd,args);
        if(!stats.retries&&!same)return view;
        const first={itemId,revision:1,sequence:1,state:'waiting',text:'Long queued title · '.repeat(17),attachments:[{resourceId,name:'local.txt'}],
          ...(mode==='attachment'?{failureReason:'attachment'}:{}),...(mode==='active'?{state:'running',executionId,claimGeneration:s.generation}:{})};
        const other={...first,itemId:otherId,text:'other',attachments:[]};
        const items=p.removed||mode==='settled'||mode==='miss'?[]:mode==='tail'?[other,{...first,sequence:2}]:
          mode==='headWithTail'?[first,{...other,sequence:2}]:mode==='otherHead'?[other]:[first];
        const messages=mode==='settled'?[{id:`cli-reply-${executionId}`,committedItem:itemId,role:'assistant',outcome:'succeeded',createdAt:1,segments:[{id:'body',kind:'text',text:'done'}]}]:[];
        const paused=!items.length||mode==='active'?null:['tail','headWithTail','otherHead'].includes(mode)?'manual':mode;
        return {...view,messages,queuePending:false,queue:{queueId:saved.queueId,version:p.version,items,paused}};
      }
      if(cmd==='watch_execution'){
        stats.watches++;if(mode!=='active'||args.execution.executionId!==executionId||args.execution.generation!==s.generation)return stale();return;
      }
      if(cmd!=='lookup_submission'&&cmd!=='change_queue')return original(cmd,args);
      const t=args.target;
      if(t.generation!==s.generation||t.projectId!==saved.projectId||t.chatArea!==saved.chatArea||t.queueId!==saved.queueId||p.fail)return stale();
      if(cmd==='change_queue'){
        stats.writes++;
        if(args.change.action!=='remove'||args.change.itemId!==itemId||args.change.revision!==1||p.removed)return stale();
        p.removed=true;p.version++;return;
      }
      if(args.submissionId!==saved.submissionId)return stale();
      if(stats.retries)stats.current++;else stats.old++;
      stats.versions.push(p.version);
      const observedVersion=p.version;
      const fault=p.fault;
      const reply=(!stats.retries&&!same)||mode==='miss'||mode==='otherHead'?null:{...saved,observedVersion,
        disposition:p.removed?'removed':mode==='settled'?'settled':mode==='active'?'active':'waiting',
        execution:mode==='settled'?{projectId:t.projectId,chatArea:t.chatArea,generation:saved.generation,executionId}:s.execution??null};
      if(p.hold){const key=p.hold;p.hold='';await wait(key);}
      if(fault==='reject')throw 'READ_FAILED';
      if(fault==='missing')return undefined;
      if(fault==='wrong')return {...saved,observedVersion,disposition:'waiting',draftRevision:saved.draftRevision+1};
      return reply;
    };
  },{mode,same});
  const update=(patch:{reported?:number;version?:number;fail?:boolean;fault?:Fault;hold?:string})=>page.evaluate(v=>{Object.assign(Reflect.get(window,'catchup'),v);},patch);
  const stats=()=>page.evaluate(()=>({...Reflect.get(window,'catchup').stats}));
  const flush=()=>page.evaluate(()=>new Promise<void>(done=>requestAnimationFrame(()=>requestAnimationFrame(()=>done()))));
  const tick=async(delay=0)=>{await page.evaluate(n=>Reflect.get(window,'tickFlow')(n),delay);await flush();};
  const wait=(name:string)=>page.waitForFunction(k=>Reflect.get(window,'catchup').gates.has(k),name);
  async function release(name:string){await wait(name);await page.evaluate(k=>Reflect.get(window,'catchup').gates.get(k)(),name);await flush();}
  const poll=async(reported?:number)=>{await update({reported});await tick();};
  const chips=chat.locator('[data-role=attachments] .attachment-pill');
  const held=chat.locator('[data-submission-pending]'),send=chat.locator('[data-role=send]');
  const read=action('reconnect'),remove=action('remove');
  const frame=await page.locator('iframe').elementHandle();
  await input.evaluate((el,name)=>{
    const files=new DataTransfer(); files.items.add(new File(['sample'],name,{type:'text/plain'}));
    const event=new Event('drop',{bubbles:true,cancelable:true});Object.defineProperty(event,'dataTransfer',{value:files});el.dispatchEvent(event);
  },file);
  await expect(chips).toHaveCount(1);await input.fill('original');await input.press('Enter');await wait('submit');
  await input.fill(draft);await input.evaluate((el:HTMLTextAreaElement)=>el.setSelectionRange(2,8,'backward'));
  if(same)await update({version:4,reported:3});
  await tick(8000);
  const retry=page.locator('.area-row .retry');
  if(!same){
    await expect(read).toBeVisible();
    expect(await stats()).toMatchObject({old:1,current:0,writes:0,watches:0});
    await update({fail:true});await poll(1);await expect(retry).toBeVisible();
  }
  async function replace(version=4,reported:number|null=3){
    await update({version,reported:reported??undefined});await retry.press('Enter');
    await expect.poll(()=>page.evaluate(()=>Reflect.get(window,'flowRights')().version)).toBe(version);await flush();
  }
  async function record(step:string){
    const rights=await page.evaluate(()=>Reflect.get(window,'flowRights')());
    const result={step,mode,...await stats(),...rights,held:await held.count(),read:await read.count(),remove:await remove.count(),resume:await action('pause').count()};
    console.log('Z76:'+JSON.stringify(result));return result;
  }
  async function kept(remounted=false){
    await expect(input).toHaveValue(draft);await expect(chips).toHaveCount(1);await expect(chips).toHaveAttribute('title',file);
    if(!remounted)expect(await frame?.evaluate(el=>el.isConnected)).toBe(true);
    expect(await stats()).toMatchObject({submit:1,stale:0});expect(blocked).toEqual([]);expect(ui.errors).toEqual([]);
  }
  return {...ui,blocked,update,stats,release,wait,tick,flush,poll,kept,replace,record,read,sendButton:send,held,remove,chips};
}

for(const mode of ['manual','attachment','failed','restarted','miss','otherHead','headWithTail'] as const){
  test(`Z76 catch up ${mode} without writing or re-reading`,async({page})=>{
    const u=await scenario(page,mode);await u.replace();
    const lag=await u.record('lag');await u.poll(4);await u.poll(4);await u.poll(4);
    const caught=await u.record('caught');await u.release('submit');await u.kept();
    expect.soft(lag).toMatchObject({old:1,poll:3,version:4,read:0,remove:0,held:1,writes:0,watches:0});
    if(mode!=='headWithTail')expect.soft(lag.current).toBe(0);
    const miss=mode==='miss'||mode==='otherHead';
    expect(caught).toMatchObject({old:1,current:1,poll:4,version:4,manual:false,read:0,held:Number(!miss),writes:0,watches:0,manage:true});
    expect(caught.reads).toBe(lag.reads);
    expect(await u.stats()).toMatchObject({submit:1,current:1,late:1,writes:0,watches:0});
    if(miss)await expect(u.sendButton).toBeEnabled();
    else {
      await expect(u.sendButton).toBeDisabled();await expect(u.remove).toHaveCount(1);
      await expect(u.action('pause')).toHaveCount(Number(mode!=='attachment'));
      await u.remove.press('Enter');await expect(u.held).toHaveCount(0);await u.kept();
      expect(await u.record('removed')).toMatchObject({submit:1,current:2,writes:1,watches:0});
    }
  });
}

for(const mode of ['tail','settled','active'] as const)test(`Z76 early positive ${mode} needs no extra lookup`,async({page})=>{
  const u=await scenario(page,mode);await u.replace();
  const lag=await u.record('positive');await u.poll(4);await u.poll(4);await u.release('submit');await u.kept();
  const counts={old:1,current:1,held:0,writes:0,watches:Number(mode==='active'),read:0};
  expect(lag).toMatchObject(counts);expect(await u.record('unchanged')).toMatchObject(counts);
});

test('Z76 same generation does not need a catch-up grant',async({page})=>{
  const u=await scenario(page,'failed','zh-cn',true);await u.kept();
  expect(await u.record('same')).toMatchObject({old:1,current:0,held:0,writes:0,watches:0,read:0});
});

test('Z76 replacement at the same confirmed version still gets its own lookup',async({page})=>{
  const u=await scenario(page,'miss');await u.replace(1,1);await u.poll(1);await u.poll(1);await u.kept();
  expect(await u.record('same-version')).toMatchObject({old:1,current:1,held:0,read:0,writes:0,versions:[1,1]});
});

test('Z76 skip queued version when the runtime is already ahead',async({page})=>{
  const u=await scenario(page,'restarted');await u.replace();const old=await u.record('skip-lag');
  await u.update({version:5});await u.poll(5);await u.poll(5);await u.kept();
  const now=await u.record('skipped');expect.soft(old.current).toBe(0);
  expect(now).toMatchObject({old:1,current:1,versions:[1,5],writes:0,held:1,remove:1,read:0,version:5});
});

for(const mode of ['manual','miss'] as const)test(`Z76 missing poll version ${mode} keeps a manual route`,async({page})=>{
  const u=await scenario(page,mode);await u.replace(4,null);await u.kept();
  const blind=await u.record('blind');expect(blind).toMatchObject({old:1,read:1,held:1,remove:0,writes:0});
  await u.poll(4);await u.poll(4);
  if(await u.read.count())await u.read.press('Enter');
  await expect(u.read).toHaveCount(0);await u.kept();
  expect(await u.record('identified')).toMatchObject({held:Number(mode==='manual'),writes:0,watches:0,submit:1});
});

for(const fault of ['reject','missing','wrong','timeout'] as const)test(`Z76 ${fault} requires deliberate retry`,async({page})=>{
  const u=await scenario(page,'manual');await u.update({fault,hold:fault==='timeout'?'timeout':''});await u.replace();
  const lag=await u.record('fault-lag');await u.poll(4);
  if(fault==='timeout'){await u.wait('timeout');await u.tick(5000);await u.release('timeout');}
  await expect(u.read).toBeVisible();await u.update({fault:'none'});await u.poll(4);await u.poll(4);
  const failed=await u.record('fault');await u.kept();
  await u.read.press('Enter');await expect(u.remove).toBeVisible();await u.kept();
  expect.soft(lag.current).toBe(0);expect(failed).toMatchObject({old:1,current:1,held:1,remove:0,read:1,writes:0,watches:0});
  expect(await u.record('manual')).toMatchObject({old:1,current:2,remove:1,read:0,writes:0,watches:0});
});

test('Z76 outstanding read is local to its mount, draft revision and generation',async({page})=>{
  const u=await scenario(page,'miss');await u.update({hold:'old'});await u.replace(4,4);await u.wait('old');
  await page.locator('.gear-anchor > button').press('Enter');await page.locator('[data-menu=settings]').press('Enter');
  await page.locator('[data-preference=language]').selectOption('de');await page.keyboard.press('Escape');
  await page.locator('[data-area=parallel]').click();await expect(u.input).toHaveValue('');await expect(u.chips).toHaveCount(0);
  await u.update({hold:'fresh'});await page.locator('[data-area=main]').click();await u.wait('fresh');
  await u.release('old');await u.release('submit');await u.kept(true);await expect(u.held).toHaveCount(1);
  await u.release('fresh');await expect(u.held).toHaveCount(0);await u.kept(true);
  expect(await u.record('remount')).toMatchObject({old:1,current:2,late:1,submit:1,writes:0,watches:0});
});

for(const language of Object.keys(languages))test(`Z76 layout ordinary row and composer ${language}`,async({page},info)=>{
  const u=await scenario(page,'attachment',language);await u.replace();await u.poll(4);
  const caught=await u.record('layout-caught');
  // Capture the same authorized reference even on an old build which needs
  // an explicit read. Keep the original pre-click verdict for the assertion.
  if(await u.read.count())await u.read.press('Enter');
  await expect(u.remove).toBeVisible();await u.action('toggle').press('Enter');await expect(u.remove).toBeHidden();await u.action('toggle').press('Enter');
  const row=u.queue.locator('li').first();
  for(const width of [760,320])for(const theme of ['light','dark'] as const){
    await page.setViewportSize({width:width===320?320:1310,height:880});await page.emulateMedia({colorScheme:theme});
    await expect(u.chat.locator('html')).toHaveAttribute('lang',language);await expect(u.chat.locator('html')).toHaveAttribute('data-theme',theme);
    await expect.poll(()=>u.chat.locator('[data-chat-view]').evaluate(el=>el.clientWidth)).toBe(width);
    await u.chips.hover();await row.hover();await u.remove.hover();await u.remove.focus();await expect(u.remove).toHaveAccessibleName(/.+/);
    await expect(u.remove).toBeInViewport({ratio:0.95});await expect(u.action('begin')).toHaveCount(0);await expect(u.sendButton).toBeDisabled();
    const notice=u.queue.locator('[data-attachment-error][role=status]');
    await expect(notice).toBeVisible();
    const scrolled=await notice.evaluate(el=>{
      const max=el.scrollHeight-el.clientHeight;
      if(max<=1)return false;
      el.scrollTop=max;
      const reached=getComputedStyle(el).overflowY==='auto' && Math.abs(max-el.scrollTop)<=1;
      el.scrollTop=0;
      if(!reached)throw Error('attachment notice is clipped');
      return true;
    });
    expect(await u.queue.locator('.task-queue__text').first().evaluate(el=>el.scrollWidth>el.clientWidth&&getComputedStyle(el).textOverflow==='ellipsis')).toBe(true);
    const metrics=await u.input.evaluate((el:HTMLTextAreaElement)=>{
      const doc=el.ownerDocument,style=(n:Element)=>{const c=getComputedStyle(n);return [c.fontSize,c.lineHeight,c.padding,c.borderTopWidth,c.alignItems,c.gap];};
      const overflow=Math.max(...Array.from(doc.querySelectorAll('html,[data-chat-view],.task-queue,.task-queue__bar,.task-queue li,.task-queue__actions,[data-role=composer-shell]'),e=>e.scrollWidth-e.clientWidth));
      return {row:style(doc.querySelector('.task-queue li')!),input:style(el),button:style(doc.querySelector('[data-queue-action=remove]')!),overflow,selection:[el.selectionStart,el.selectionEnd,el.selectionDirection]};
    });
    console.log('Z76:'+JSON.stringify({step:'layout',language,width,theme,scrolled,...metrics}));
    expect(metrics.selection).toEqual([2,8,'backward']);expect(metrics.overflow).toBeLessThanOrEqual(1);await u.kept();
    if(language==='de'&&width===320&&theme==='light'||language==='zh-cn'&&width===760&&theme==='dark'){
      await u.queue.screenshot({path:info.outputPath(`row-${width}.png`),animations:'disabled'});
      await u.input.screenshot({path:info.outputPath(`input-${width}.png`),animations:'disabled'});
    }
  }
  expect(caught).toMatchObject({read:0,remove:1,current:1,old:1,submit:1,writes:0,watches:0});
});

test('Z76 deferred head survives a remount and a contradictory later miss',async({page})=>{
  const u=await scenario(page,'headWithTail');await u.replace();
  expect(await u.record('before-remount')).toMatchObject({old:1,current:1,poll:3,version:4,held:1,remove:0});
  await page.locator('[data-area=parallel]').click();await expect(u.input).toHaveValue('');
  // A later successful miss is not a removal receipt for the previously observed head.
  await page.evaluate(()=>{
    const api=Reflect.get(window,'__TAURI_INTERNALS__'),invoke=api.invoke;
    Reflect.get(window,'catchup').removed=true;
    api.invoke=async(cmd:string,args:any)=>{const reply=await invoke(cmd,args);return cmd==='lookup_submission'?null:reply;};
  });
  await u.update({version:5,hold:'later'});await u.poll(5);
  await page.locator('[data-area=main]').click();await u.wait('later');await u.release('later');
  await u.release('submit');await u.kept(true);
  expect(await u.record('contradiction')).toMatchObject({old:1,current:2,held:1,read:1,remove:0,writes:0,watches:0});
  await expect(u.sendButton).toBeDisabled();
});

test('Z76 deferred head keeps its read key during a blind manual refresh',async({page})=>{
  const u=await scenario(page,'headWithTail');await u.replace(4,null);
  expect(await u.record('blind-early')).toMatchObject({old:1,current:1,read:1,held:1,remove:0});
  const reads=(await u.stats()).reads;
  await u.read.press('Enter');await expect.poll(async()=>(await u.stats()).reads).toBe(reads+1);await u.flush();
  await u.poll(4);await u.poll(4);await u.kept();
  expect(await u.record('blind-caught')).toMatchObject({old:1,current:1,read:0,held:1,remove:1,manage:true,writes:0,watches:0});
});

test('Z76 deferred negative with multiple rows is not queried twice',async({page})=>{
  const u=await scenario(page,'headWithTail');
  await page.evaluate(()=>{
    const api=Reflect.get(window,'__TAURI_INTERNALS__'),invoke=api.invoke;
    api.invoke=async(cmd:string,args:any)=>{const reply=await invoke(cmd,args);return cmd==='lookup_submission'?null:reply;};
  });
  await u.replace();
  expect(await u.record('negative-early')).toMatchObject({old:1,current:1,read:0,held:1,remove:0});
  await u.poll(4);await u.poll(4);await u.kept();
  expect(await u.record('negative-caught')).toMatchObject({old:1,current:1,read:0,held:0,writes:0,watches:0});
});

for(const pause of ['stopped','noProgress'] as const)test(`Z76 ${pause} missing version never waits silently`,async({page})=>{
  const u=await flowPage(page,pause);await u.replace(true);
  await page.evaluate(()=>{
    const api=Reflect.get(window,'__TAURI_INTERNALS__'),invoke=api.invoke;
    api.invoke=async(c:string,a:any)=>{const value=await invoke(c,a);if(c==='runtime_states')delete value[0].queueVersion;return value;};
  });
  await u.poll();await u.kept();expect(await u.record('missing-version')).toMatchObject({queries:0,changes:0,watches:0,reread:1,trigger:0});
});

test('Z77 late lookup after language, area and generation changes keeps literal targets and the attached draft',async({page})=>{
  const u=await scenario(page,'miss');
  const outside='https://example.com/'+ 'long-'.repeat(25);
  const text='`[a](docs/a.md` `example https://inside.invalid/a` '+outside+'\n![x](https://inside.invalid/b)';
  await u.input.fill(text);
  await u.update({hold:'retired'});await u.replace(4,4);await u.wait('retired');
  await page.locator('.gear-anchor > button').press('Enter');await page.locator('[data-menu=settings]').press('Enter');
  await page.locator('[data-preference=language]').selectOption('de');await page.keyboard.press('Escape');
  await expect(u.chat.locator('html')).toHaveAttribute('lang','de');
  await page.locator('[data-area=parallel]').click();await expect(u.input).toHaveValue('');await expect(u.chips).toHaveCount(0);
  // Render an independent history row with the same sample; never send the draft to make a bubble.
  await page.evaluate(text=>{
    const api=Reflect.get(window,'__TAURI_INTERNALS__'),invoke=api.invoke;
    api.invoke=async(cmd:string,args:any)=>{
      const result=await invoke(cmd,args);
      if(cmd!=='load_area'||args.chatArea!=='main')return result;
      return {...result,messages:[{id:'joint',role:'user',createdAt:1,segments:[{kind:'text',text}]}]};
    };
  },text);
  await u.update({hold:'current'});await page.locator('[data-area=main]').click();await u.wait('current');
  const user=u.chat.locator('[data-role=user] .userMessage_07S1Yg');
  async function preserved(){
    await expect(u.input).toHaveValue(text);await expect(u.chips).toHaveCount(1);await expect(u.chips).toHaveAttribute('title',file);
    await userReport(user,text.split('\n'),[[outside],[]],'joint');
    await expect(user.locator('a')).toHaveCount(1);await expect(user.locator('a')).toHaveAttribute('href',outside);
    expect(u.errors).toEqual([]);expect(u.blocked).toEqual([]);
  }
  await u.release('retired');await u.release('submit');await expect(u.held).toHaveCount(1);await preserved();
  await u.release('current');await expect(u.held).toHaveCount(0);await preserved();await u.poll(4);
  const counts=await u.stats();
  expect(counts).toMatchObject({submit:1,old:1,current:2,late:1,stale:0,writes:0,watches:0});
  expect(await page.evaluate(()=>Reflect.get(window,'fifo').calls.length)).toBe(0);
  console.log('Z77:'+JSON.stringify({step:'joint-draft',...counts,inside:0,outside:1,files:1}));
});

test('Z77 stale query and menu cannot bind to the next owner of the same version',async({page})=>{
  const u=await flowPage(page,'stopped',{late:true});
  await u.replace();await u.trigger.press('Enter');await expect(u.button('continue')).toBeEnabled();
  await u.poll({failed:true});await u.hold('query');await u.replace();await u.waitFor('query');
  await u.poll({failed:true});await u.replace();
  expect(await u.record('pending')).toMatchObject({version:u.base,retries:3,queries:2,owner:false,changes:0});
  await u.release('query');await u.release('submit');await expect(u.trigger).toBeVisible();
  await u.input.evaluate(()=>Reflect.get(window,'oldChoice')('continue'));
  expect(await u.record('stale')).toMatchObject({version:u.base,queries:3,owner:true,clear:false,resume:false,changes:0,watches:0});
  if(await u.dialog.isVisible())await u.button('dismiss').press('Enter');
  await u.kept();await u.trigger.press('Enter');await u.button('continue').press('Enter');await u.kept(false);
  await expect.poll(u.stats).toMatchObject({queries:4,submits:1,changes:1,watches:1,stale:0,late:1});
  await u.input.evaluate(()=>Reflect.get(window,'oldChoice')('continue'));
  const counts=await u.stats();expect(counts).toMatchObject({changes:1,watches:1});
  console.log('Z77:'+JSON.stringify({step:'joint-menu',...counts}));
});
