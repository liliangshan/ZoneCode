import {expect, type Page} from '@playwright/test';
import {desktopQueue} from './desktopQueue';

type Pause = 'stopped' | 'noProgress' | 'attachment' | 'review';
type Gate = 'read' | 'query' | 'submit';
type Patch = {version?:number; context?:number; outcome?:'unknown'|'cancelled'|null; execution?:boolean; failed?:boolean};

// Hold the real Workspace refresh callback rather than waiting a guessed number of polls.
// Keep the iframe's own callbacks, modal and communication with the desktop bridge intact.
export async function observe(page:Page) {
  const blocked:string[]=[];
  await page.context().route('**/*',async route=>{
    const url=new URL(route.request().url());
    if(url.origin!=='http://127.0.0.1:1421'){blocked.push(url.protocol);return route.abort();}
    if(url.pathname!=='/src/bridge/execution.ts')return route.continue();
    // Observation only, in the served test module. No extra update, lookup or mutation.
    const response=await route.fetch(),code=await response.text(),mark='function showQueue() {';
    expect(code.split(mark)).toHaveLength(2);
    await route.fulfill({response,body:code.replace(mark,`window.flowRights = () => ({
      version:queue.version, generation:runtime?.generation, poll:runtime?.queueVersion,
      context:runtime?.contextGeneration, outcome:runtime?.outcome??null, execution:!!runtime?.execution,
      owner:!!owner(queue.items[0]?.itemId), manage:canManageQueue(), manual:manualRead,
      waiting:!!waiting, proof:!!waiting && !!runtime && canManageWaiting(waiting,confirmed,runtime)
    }); ${mark}`)});
  });
  await page.addInitScript(()=>{
    if(window===top){
      const timer=window.setTimeout.bind(window), cancel=window.clearTimeout.bind(window);
      let id=0;
      const clocks=new Map<number,{delay:number;run:()=>void}>();
      window.setTimeout=((fn:TimerHandler,ms:number,...args:unknown[])=>{
        if(typeof fn==='function' && (([150,250,1500].includes(ms)&&fn.name==='refresh') || ms===8000 || ms===5000)){
          clocks.set(--id,{delay:ms,run:()=>fn(...args)});return id;
        }
        return timer(fn,ms,...args);
      }) as typeof window.setTimeout;
      window.clearTimeout=((token?:number)=>{if(token===undefined || !clocks.delete(token))cancel(token);}) as typeof window.clearTimeout;
      Reflect.set(window,'tickFlow',(delay:number)=>{
        const entry=[...clocks].find(([,c])=>delay?c.delay===delay:c.delay<=1500);
        if(!entry)throw Error('no scheduled callback');
        clocks.delete(entry[0]);entry[1].run();
      });
      return;
    }
    Object.defineProperty(window,'startChat',{configurable:true,set(start){
      Object.defineProperty(window,'startChat',{value(host:any,...rest:unknown[]){
        const ui=start(host,...rest),receive=ui.receive;
        let visible=false,paints=0,failedKey:object|undefined;
        Reflect.set(window,'flowPanel',()=>({visible,paints}));
        Reflect.set(window,'oldRemove',()=>host.postMessage({type:'queue/edit',action:'remove',...failedKey}));
        Reflect.set(window,'oldChoice',(choice:string)=>host.postMessage({type:'taskFlow/restoreChoice',choice}));
        ui.receive=(message:any)=>{
          if(message.type==='queue/snapshot'){
            visible=!!message.snapshot.canManage;paints++;
            const row=message.snapshot.items.find((r:any)=>r.state==='failed');
            if(row)failedKey={queueId:message.snapshot.queueId,itemId:row.itemId,revision:row.revision};
          }
          return receive(message);
        };
        return ui;
      }});
    }});
  });
  return blocked;
}

export async function flowPage(page:Page,pause:Pause,opts:{language?:string;late?:boolean;legacy?:boolean;tail?:boolean}={}){
  const blocked=await observe(page);
  const ui=await desktopQueue(page,true,{language:opts.language??'zh-cn',contextGeneration:4,modelLabel:'Long local model · '.repeat(8)});
  const {input,chat,action}=ui;
  const original=await page.locator('iframe').elementHandle();
  const base=pause==='noProgress'?18:pause==='stopped'?12:4;
  await page.evaluate(({pause,base,legacy,tail,late})=>{
    const api=Reflect.get(window,'__TAURI_INTERNALS__'),invoke=api.invoke.bind(api);
    const stats={submits:0,retries:0,queries:0,changes:0,watches:0,stale:0,reads:0,polls:0,copies:0,late:0,action:''};
    const gates=new Map<string,()=>void>(),hold=new Set<string>(['submit']);
    const nextId=crypto.randomUUID(),itemId=crypto.randomUUID(),prior=crypto.randomUUID(),secondId=crypto.randomUUID();
    const exhausted=pause==='noProgress',ordinary=pause==='attachment',review=pause==='review';
    const revision=ordinary?1:exhausted?6:4;
    const stepId='current-step';
    let receipt:any, poll:any, failed=true, version=base, failQuery=false, appended=false;
    const resourceId=crypto.randomUUID();
    const context=4;
    const wait=(key:string)=>{
      if(!hold.delete(key))return;
      return new Promise<void>(done=>gates.set(key,()=>{gates.delete(key);done();}));
    };
    function state(patch:Patch={}){
      const {projectId,chatArea,queueId}=receipt,generation=receipt.generation+stats.retries;
      const active=stats.action==='resumeFlow',error=patch.failed??failed;
      const execution=active?{projectId,chatArea,generation,executionId:nextId}:patch.execution?{projectId,chatArea,generation,executionId:prior}:undefined;
      return {projectId,chatArea,generation,conversationId:queueId,contextGeneration:patch.context??context,
        pid:error?null:23,cwd:'/fixture',failure:error?'exited':null,executionReady:!error,
        status:error?'failed':active?'running':'idle',execution,outcome:patch.outcome??undefined,queueVersion:patch.version??version};
    }
    function snapshot(){
      const active=stats.action==='resumeFlow';
      const plan={title:'Long workflow title · '.repeat(12),summary:'summary',tasks:[
        {id:stepId,title:'Check the pending step · '.repeat(7),description:'',status:'pending'},
        {id:'next',title:'Next',description:'',status:'pending'}]};
      const row={itemId,sequence:1,text:'@llsccai-task '+'fixture-'.repeat(30),attachments:[],revision:revision+Number(active),
        state:review?'unknown':active?'running':'waiting',...(active?{executionId:nextId}:review?{executionId:prior,claimGeneration:receipt.generation}:{}),
        taskFlow:true,plan,flowDone:0,flowStatus:{stepId,reason:review?'review':active?'ready':exhausted?'exhausted':'hold',
          retriesUsed:exhausted?(active?0:3):1,requiresReview:review}};
      const first=ordinary?{itemId,revision,sequence:1,text:'ordinary',state:'waiting',failureReason:'attachment',
        attachments:[{resourceId,name:'fixture.txt'}]}:row;
      const items:any[]=stats.action==='clearFlow'||stats.action==='remove'?[]:[first];
      if(legacy || tail || appended)items.push({itemId:secondId,revision:1,sequence:2,text:'retained tail',attachments:[],state:legacy?'failed':'waiting'});
      if(tail && ordinary)items.push({...row,itemId:nextId,sequence:3,revision:1,plan:undefined,flowStatus:{stepId:null,reason:'ready',requiresReview:false,retriesUsed:0}});
      return {queueId:receipt.queueId,version,items,paused:stats.action?(active||!items.length?null:'manual'):review?'unknown':pause};
    }
    function stale():never{stats.stale++;throw 'STALE';}
    Object.defineProperty(navigator,'clipboard',{configurable:true,value:{writeText:async(text:string)=>{if(text!=='retained tail')return stale();stats.copies++;}}});
    Reflect.set(window,'probe67',{
      stats, gates, hold, set:(v:number)=>{version=v;appended=true;},fail:(v:boolean)=>{failQuery=v;},
      poll:(patch:Patch)=>{failed=patch.failed??failed;poll=state(patch);Reflect.get(window,'tickFlow')(0);},
    });
    api.invoke=async(cmd:string,args:any)=>{
      if(cmd==='save_preferences')return;
      if(cmd==='submit_execution'){
        const {projectId,chatArea,queueId,generation,submissionId,draftRevision,workflow,attachments}=args.input;
        if(++stats.submits!==1||workflow===ordinary||attachments.length!==Number(ordinary)||chatArea!=='main')return stale();
        receipt={projectId,chatArea,queueId,generation,submissionId,draftRevision,version:2,itemId,kind:'saved',execution:null};
        await wait('submit');
        if(late){stats.late++;return {...receipt,execution:{projectId,chatArea,generation,executionId:prior}};}
        throw 'DURABILITY_UNCERTAIN';
      }
      if(!receipt)return invoke(cmd,args);
      if(cmd==='runtime_states'){
        const sampled=poll;stats.polls++;await wait('poll');return [sampled];
      }
      if(cmd==='retry_runtime'){
        const old=state();if(!old.failure || args.generation!==old.generation || args.chatArea!=='main')return stale();
        failed=false;stats.retries++;
        const start={...state(),status:'starting',executionReady:false};
        await wait('start');return start;
      }
      if(cmd==='load_area' && args.chatArea==='main'){
        stats.reads++;
        const queue=snapshot();
        await wait('read');
        return {...await invoke(cmd,args),imageContext:context,queuePending:false,queue};
      }
      if(cmd==='watch_execution'){
        stats.watches++;
        if(args.execution.executionId!==nextId || args.execution.generation!==state().generation || stats.action!=='resumeFlow')return stale();
        return;
      }
      if(cmd!=='lookup_submission' && cmd!=='change_queue')return invoke(cmd,args);
      const s=state(),target=args.target;
      if(target.projectId!==receipt.projectId||target.chatArea!=='main'||target.generation!==s.generation||target.queueId!==receipt.queueId||s.failure)return stale();
      if(cmd==='lookup_submission'){
        stats.queries++;if(args.submissionId!==receipt.submissionId)return stale();
        const result={...receipt,observedVersion:version,execution:review?{projectId:s.projectId,chatArea:s.chatArea,generation:receipt.generation,executionId:prior}:s.execution??null,
          disposition:review?'unknown':s.execution?'active':stats.action==='remove'?'removed':stats.action?'cleared':'waiting'};
        const error=failQuery;
        await wait('query');
        if(error)throw 'READ_FAILED';
        return result;
      }
      stats.changes++;
      const c=args.change;
      if(!stats.retries || stats.action || c.itemId!==itemId || c.revision!==revision || review ||
        !(ordinary?c.action==='remove':c.version===version && (c.action==='clearFlow'||c.action==='resumeFlow' && c.stepId===stepId)))return stale();
      stats.action=c.action;version+=c.action==='resumeFlow'?2:1;
    };
  },{base,pause,...opts});
  const stats=()=>page.evaluate(()=>({...Reflect.get(window,'probe67').stats}));
  const rights=()=>page.evaluate(()=>Reflect.get(window,'flowRights')());
  const panel=()=>input.evaluate(()=>Reflect.get(window,'flowPanel')());
  const waitFor=(key:string)=>page.waitForFunction(k=>Reflect.get(window,'probe67').gates.has(k),key);
  const hold=(key:Gate)=>page.evaluate(k=>{Reflect.get(window,'probe67').hold.add(k);},key);
  const release=async(key:string)=>{
    await waitFor(key);
    await page.evaluate(async k=>{
      Reflect.get(window,'probe67').gates.get(k)();
      await new Promise<void>(done=>requestAnimationFrame(()=>requestAnimationFrame(()=>done())));
    },key);
  };
  const poll=async(patch:Patch={})=>{
    await page.evaluate(p=>{const probe=Reflect.get(window,'probe67');probe.hold.add('poll');probe.poll(p);},patch);
    await release('poll');
  };
  const version=(v:number)=>page.evaluate(n=>Reflect.get(window,'probe67').set(n),v);
  const failure=(v:boolean)=>page.evaluate(value=>Reflect.get(window,'probe67').fail(value),v);
  const trigger=action('pause'),dialog=chat.locator('[data-role=task-restore]');
  const button=(key:string)=>chat.locator(`[data-role=task-restore-${key}]`);
  const shortcut=chat.locator('[data-i18n=ccTaskFlow]');
  const chips=chat.locator('[data-role=attachments] .attachment-pill');
  const retry=page.locator('.area-row .retry');
  const attach=async()=>{
    await input.evaluate(el=>{
      const dt=new DataTransfer();dt.items.add(new File(['sample'],'draft.txt',{type:'text/plain'}));
      const event=new Event('drop',{bubbles:true,cancelable:true});Object.defineProperty(event,'dataTransfer',{value:dt});el.dispatchEvent(event);
    });
    await expect(chips).toHaveCount(1);
  };
  if(pause==='attachment')await attach();
  await input.fill(pause==='attachment'?'ordinary':'@llsccai-task fixture');await input.press('Enter');
  await waitFor('submit');
  // The new draft and file are created before the delayed acknowledgement, not attached to a flow.
  const draft='new draft\nhttps://fixture.invalid/'+'draft-'.repeat(15);
  await input.fill(draft);
  if(pause!=='attachment')await attach();
  await input.evaluate((el:HTMLTextAreaElement)=>el.setSelectionRange(2,8,'backward'));
  await poll();await expect(retry).toBeVisible();await expect(chat.locator('[data-cli-input]')).toHaveCount(0);
  if(opts.late)await page.evaluate(()=>Reflect.get(window,'tickFlow')(8000));
  else await release('submit');
  const held=chat.locator('[data-submission-pending]');
  await expect(held).toHaveCount(1);
  async function replace(lag=false){
    await hold('read');
    await page.evaluate(()=>{Reflect.get(window,'probe67').hold.add('start');});
    await retry.click();await waitFor('start');
    // Idle poll sampled after handshake, but before an append behind the paused head.
    await page.evaluate(()=>{const p=Reflect.get(window,'probe67');p.hold.add('poll');p.poll({});});
    await waitFor('poll');
    if(lag)await version(base+1);
    await release('poll');await waitFor('read');
    await release('start'); // late starting reply must not roll back idle
    await release('read');
  }
  async function kept(pending=true){
    await expect(held).toHaveCount(Number(pending));await expect(input).toHaveValue(draft);
    await expect(chips).toHaveCount(1);
    if(pending)await expect(chat.locator('[data-role=send]')).toBeDisabled();
    expect(await original?.evaluate(el=>el.isConnected)).toBe(true);
    expect(await stats()).toMatchObject({submits:1,stale:0});expect(ui.errors).toEqual([]);expect(blocked).toEqual([]);
  }
  async function record(label:string){
    const state={label,pause,...await stats(),...await rights(),...await panel(),trigger:await trigger.count(),reread:await action('reconnect').count(),
      clear:await dialog.isVisible()&&await button('clear').isEnabled(),resume:await dialog.isVisible()&&await button('continue').isEnabled()};
    console.log('Z67:'+JSON.stringify(state));return state;
  }
  return {...ui,base,poll,stats,rights,panel,record,button,trigger,dialog,shortcut,kept,hold,release,waitFor,version,failure,replace,held,chips,draft};
}
