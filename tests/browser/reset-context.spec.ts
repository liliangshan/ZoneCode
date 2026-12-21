import { expect, test, type Page } from '@playwright/test';
import { languages, translator, type Language } from '../../src/i18n/index.ts';

const notices = {
  busy: '当前区域仍有未结束的任务，上下文未重置。', rejected: '上下文未重置，请刷新本区状态。',
  committed: '上下文已重置，新实例尚未就绪。请重试启动。', uncertain: '上下文保存结果待核对，请重新读取本区记录。',
  unknown: '上下文重置未确认，请核对本区状态。', success: '已重置当前区域的上下文，历史记录仍可查看。',
} as const;
type Outcome = 0 | 8 | 9 | keyof typeof notices | 'wrongQueue' | 'wrongContext' | 'malformed' | 'wrongArea' | 'uncertainReady' | 'lostAfterCommit' | 'foreignLabel';
const attachment = 'review-'.repeat(15) + 'note.txt';
const draft = 'first line\nsecond line';

/** The reply and the runtime poll are independently releasable. Neither performs a reset on read. */
async function desktop(page: Page, language: Language = 'zh-cn') {
  const errors: string[] = [];
  page.on('pageerror', e => errors.push(e.name));
  await page.route(/^https?:\/\/(?!127\.0\.0\.1:1421\/|localhost:1421\/)/, route => route.abort());
  await page.addInitScript(({language, notices}) => {
    if (window !== top) return;
    const projectId = crypto.randomUUID(), provider = crypto.randomUUID(), revision = crypto.randomUUID();
    const states = ['main','parallel'].map((chatArea,i) => ({projectId, chatArea, generation:9+i, contextGeneration:7+i,
      conversationId:crypto.randomUUID(), queueVersion:3, status:'idle', failure:null as string|null, pid:410+i as number|null,
      cwd:'/fixture/reset', executionReady:true}));
    const main = states[0]!, taskId = crypto.randomUUID();
    const scope = {projectId,chatArea:'main',queueId:main.conversationId,contextGeneration:7};
    const files = ['svg','png'].map(format => ({id:crypto.randomUUID(), format, bytes:12,
      relativePath: `.LLSOAI/openapi-image-generation/images/old.${format}`}));
    const messages = [{id:`image-result-${taskId}`,role:'user',createdAt:1,segments:[{id:'body',kind:'text',text:'historical image'}],
      imageResult:{scope,taskId,model:'local',size:'512x512',status:'succeeded',images:files}},
      {id:'history',role:'assistant',createdAt:2,segments:[{id:'body',kind:'text',text:'history https://example.com/'+ 'x'.repeat(164)+'\n```ts\n'+ 'let a = 1; '.repeat(54)+'\n```'}]}];
    const counts = {reset:0,retry:0,writes:0,read:0,polls:0,opens:[] as number[],tasks:[] as number[],targets:[] as number[],replies:[] as number[]};
    const gate = {counts, outcome:'success' as Outcome, hold:false, release:()=>{}, holdRetry:false, releaseRetry:()=>{},
      ready(){ Object.assign(main,{status:'idle',executionReady:true,failure:null,pid:515}); },
      later(){ Object.assign(main,{generation:17,contextGeneration:10}); this.ready(); }};
    Object.assign(window,{isTauri:true,resetTest:gate,__TAURI_INTERNALS__:{transformCallback:()=>1,unregisterCallback:()=>{},
      async invoke(cmd:string,args:any) {
        if(cmd==='list_projects') return {projects:[{projectId,displayName:'Reset '+ 'long-name-'.repeat(15),path:main.cwd,state:'open',runtimes:structuredClone(states)}],setup:{finished:true}};
        if(cmd==='runtime_states') {counts.polls++; return structuredClone(states);}
        if(cmd==='load_preferences') return {theme:'system',language,size:'normal',uiFont:'system',chatFont:'inherit'};
        if(cmd==='save_preferences') return;
        if(cmd==='list_providers') return [{id:provider,revision,protocol:'anthropic',models:['local/model'],defaultModel:'local/model',enabled:true,name:'Local'}];
        if(cmd==='load_area') {
          const area=states.find(s=>s.chatArea===args.chatArea && s.projectId===args.projectId)!;
          if(area===main) counts.read++;
          return structuredClone({...args,state:'open',imageContext:area.contextGeneration,messages:area===main?messages:[],draft:{text:'',attachments:[]},
            queue:{queueId:area.conversationId,version:area.queueVersion,items:[],paused:null},selection:{normal:null,taskFlow:null,compaction:null},
            policy:{permissionMode:'acceptEdits',autoCompact:false,reasoningEffort:'auto'}});
        }
        if(cmd==='reset_context') {
          counts.reset++; const t=args.target; counts.targets.push(t.generation);
          if(t.projectId!==projectId || t.chatArea!=='main' || t.queueId!==main.conversationId || t.generation!==main.generation || args.version!==3) throw 'invalid';
          const o=gate.outcome, result={...main,generation:main.generation+2,contextGeneration:main.contextGeneration+1,status:'starting',executionReady:false};
          if(gate.hold) await new Promise<void>(resolve=>{gate.release=resolve;});
          // Malformed receipts change only the wire generation, never the authoritative poll.
          if(typeof o==='number') {counts.replies.push(o); return {...result,generation:o};}
          if(o==='success') counts.replies.push(result.generation);
          if(o==='busy' || o==='rejected') throw notices[o];
          if(o==='unknown') throw 'opaque IPC error';
          if(o==='foreignLabel') throw notices.success;
          if(o==='wrongArea') return {...result,chatArea:'parallel'};
          if(o==='wrongQueue') return {...result,conversationId:states[1]!.conversationId};
          if(o==='wrongContext') return {...result,contextGeneration:main.contextGeneration};
          if(o==='malformed') return {...result,contextGeneration:undefined};
          if(main.generation===t.generation) Object.assign(main,result);
          if(o==='lostAfterCommit' || o==='uncertainReady') {
            gate.ready(); throw o==='uncertainReady'?notices.uncertain:'lost';
          }
          if(o==='committed' || o==='uncertain') {
            Object.assign(main,{failure:'spawn',status:'failed',pid:null}); throw notices[o];
          }
          return result;
        }
        if(cmd==='retry_runtime') {
          counts.retry++; counts.targets.push(args.generation);
          if(main.status!=='failed'||args.generation!==main.generation||args.projectId!==projectId||args.chatArea!=='main') throw 'invalid';
          if(gate.holdRetry) await new Promise<void>(resolve=>{gate.releaseRetry=resolve;});
          main.generation++; gate.ready(); return structuredClone(main);
        }
        if(cmd==='image_open' || cmd==='image_tasks') {
          const s=args.scope, a=states.find(a=>a.projectId===s.projectId&&a.chatArea===s.chatArea&&a.conversationId===s.queueId);
          (cmd==='image_open'?counts.opens:counts.tasks).push(a?s.contextGeneration:-1);
          if(cmd==='image_tasks') return [];
          return args.imageId===files[0]!.id ? {source:'svg'} : {url:document.createElement('canvas').toDataURL()};
        }
        if(cmd==='image_config') return {revision,config:{enabled:false,source:'provider',providerId:provider,modelId:'local/model'}};
        if(/^(submit_execution|change_queue|watch_execution|image_generate|change_conversation)$/.test(cmd)) counts.writes++;
        throw 'unsupported';
      }}});
  },{language,notices});
  await page.setViewportSize({width:1310,height:880}); await page.goto('/');
  await page.locator('[data-area=main]').click();
  const chat=page.frameLocator('iframe'), input=chat.locator('[data-role=composer]'), send=chat.locator('[data-role=send]');
  const notice=page.locator('.layout-notice [role=status]'), trigger=page.locator('.history-actions > button');
  const menu=page.locator('.history-menu'), retry=page.locator('.area-row .retry');
  const t=translator(language);
  const counts=()=>page.evaluate(()=>Reflect.get(window,'resetTest').counts as {reset:number;retry:number;read:number;polls:number;opens:number[];tasks:number[];targets:number[];replies:number[];writes:number});
  const call=(action:'release'|'ready'|'later'|'releaseRetry')=>page.evaluate(key=>Reflect.get(window,'resetTest')[key](),action);
  const label=(name:keyof typeof notices)=>t(notices[name]);
  const resetButton=menu.getByRole('button',{name:t('重置上下文'),exact:true});
  async function reset(outcome:Outcome,hold=false) {
    await page.evaluate(opts=>Object.assign(Reflect.get(window,'resetTest'),opts) && true,{outcome,hold});
    await trigger.press('Enter'); await resetButton.press('Space');
    await expect(trigger).toBeFocused();
  }
  async function picker() {
    const n=(await counts()).tasks.length;
    await chat.locator('[data-role=composer-image-chip]').click();
    await expect(page.locator('dialog.desktop-image')).toBeVisible();
    await expect.poll(async()=>(await counts()).tasks.length).toBe(n+1);
    await page.keyboard.press('Escape'); await expect(page.locator('dialog.desktop-image')).toHaveCount(0);
    return (await counts()).tasks.at(-1);
  }
  await expect(chat.locator('[data-cli-input]')).toBeVisible();
  await expect(chat.locator('[data-id=history]')).toContainText('history');
  await expect(chat.locator('.chat-image-preview img')).toBeVisible();
  await input.fill(draft); await expect(send).toBeEnabled();
  const file=page.waitForEvent('filechooser'); await chat.locator('[data-role=attach-file]').click();
  await (await file).setFiles({name:attachment,mimeType:'text/plain',buffer:Buffer.from('fixture')});
  const chip=chat.locator('[data-role=attachments] .attachment-pill');
  await expect(chip).toHaveAttribute('title',attachment);
  async function retained() {
    await expect(input).toHaveValue(draft); await expect(chip).toHaveAttribute('title',attachment);
    await expect(chat.locator('[data-id=history]')).toContainText('history');
    expect((await counts()).writes).toBe(0); expect(errors).toEqual([]);
  }
  return {reset,resetButton,notice,trigger,menu,retry,chat,input,send,counts,call,picker,retained,label,t};
}

test('Z72 busy, rejected and lost replies never claim a reset',async({page})=>{
  const d=await desktop(page);
  for(const kind of ['busy','rejected','unknown','wrongQueue','wrongContext','malformed','wrongArea'] as const) {
    await d.reset(kind);
    await expect(d.notice).not.toContainText('CLI');
    expect.soft(await d.notice.textContent(),kind).toBe(d.label(kind==='busy'||kind==='rejected'?kind:'unknown'));
    await expect(d.retry).toHaveCount(0); await expect(d.send).toBeEnabled();
  }
  expect(await d.picker()).toBe(7); await d.retained();
  expect(await d.counts()).toMatchObject({reset:7,retry:0,targets:Array(7).fill(9)});
});

for (const outcome of ['committed','uncertain'] as const) test(`Z72 ${outcome} only retries the failed owner`,async({page})=>{
  const d=await desktop(page);
  await d.reset(outcome,true);
  await d.trigger.press('Enter'); await expect(d.resetButton).toBeDisabled(); await d.resetButton.evaluate(b=>(b as HTMLButtonElement).click());
  await page.keyboard.press('Escape'); await expect(d.trigger).toBeFocused();
  await d.call('release'); await expect(d.notice).not.toContainText('CLI');
  expect.soft(await d.notice.textContent()).toBe(d.label(outcome));
  await d.trigger.press('Enter'); expect.soft(await d.resetButton.evaluateAll(buttons=>buttons.some(b=>!b.hasAttribute('disabled')))).toBe(false);
  await page.keyboard.press('Escape'); await expect(d.retry).toBeVisible(); await expect(d.send).toBeDisabled();
  await d.retained(); expect(await d.counts()).toMatchObject({reset:1,retry:0});
  await page.evaluate(()=>{Reflect.get(window,'resetTest').holdRetry=true;});
  await d.retry.press('Enter'); await d.retry.press('Space');
  expect(await d.counts()).toMatchObject({reset:1,retry:1,targets:[9,11]}); await d.call('releaseRetry');
  await expect(d.retry).toHaveCount(0); await expect(d.send).toBeEnabled();
  expect.soft(await d.picker()).toBe(8); await d.retained();
  await page.locator('[data-area=parallel]').click(); await expect(d.input).toHaveValue('');
  await page.locator('[data-area=main]').click(); await d.retained();
  expect(await d.picker()).toBe(8); expect(await d.counts()).toMatchObject({reset:1,retry:1,targets:[9,11]});
});

test('Z72 starting receipt gates execution and revokes old image actions without remount',async({page})=>{
  const d=await desktop(page);
  const file=d.chat.locator('button.chat-image-file').filter({hasText:'old.svg'}), thumbnail=d.chat.locator('.chat-image-preview');
  for(const link of [file,thumbnail]) {
    await link.press('Enter'); await expect(page.locator('dialog.image-preview')).toBeVisible(); await page.keyboard.press('Escape');
  }
  const frame=await page.locator('iframe').elementHandle();
  await d.reset('success'); await expect(d.notice).toHaveText(d.label('success'));
  await expect(d.send).toBeDisabled(); await d.trigger.press('Enter'); expect.soft(await d.resetButton.count()).toBe(0);
  await page.keyboard.press('Escape'); await d.call('ready'); await expect(d.send).toBeEnabled();
  const n=(await d.counts()).opens.length;
  for(const link of [file,thumbnail]) {
    if(await link.isVisible() && await link.isEnabled()) await link.press('Enter');
    await page.evaluate(()=>new Promise<void>(resolve=>requestAnimationFrame(()=>requestAnimationFrame(()=>resolve()))));
    if(await page.locator('dialog.image-preview').count()) await page.keyboard.press('Escape');
  }
  expect.soft((await d.counts()).opens.slice(n)).toEqual([]);
  expect(await d.picker()).toBe(8); await d.retained(); expect(await frame?.evaluate(el=>el.isConnected)).toBe(true);
  expect(await d.counts()).toMatchObject({reset:1,retry:0,targets:[9]});
});

test('Z72 late old receipt cannot replace a newer poll or a different area',async({page})=>{
  const d=await desktop(page); const initial=(await d.counts()).read;
  await d.reset('success',true); await d.call('later');
  await expect.poll(async()=>(await d.counts()).read).toBeGreaterThan(initial);
  await d.input.focus(); await d.call('release'); await expect(d.input).toBeFocused();
  expect.soft(await d.picker()).toBe(10); expect.soft(await d.notice.textContent()).not.toBe(d.label('success'));
  await d.reset('success',true); await page.locator('[data-area=parallel]').click();
  // The empty iframe template precedes its desktop port. Only the bound
  // document can receive a late IPC result or open a scoped picker.
  await expect(d.chat.locator('[data-cli-input]')).toBeVisible(); await expect(d.input).toHaveValue('');
  await d.input.fill('peer'); await d.call('release'); expect(await d.picker()).toBe(8);
  await expect(d.input).toHaveValue('peer'); await expect(d.notice).not.toHaveText(d.label('success'));
  await page.locator('[data-area=main]').click(); await d.retained(); expect(await d.picker()).toBe(11);
  expect(await d.counts()).toMatchObject({reset:2,retry:0,targets:[9,17]});
});

for(const outcome of ['lostAfterCommit','uncertainReady'] as const) test(`Z72 ${outcome} a ready poll proves scope, not durability`,async({page})=>{
  const d=await desktop(page); const initial=(await d.counts()).read;
  await d.reset(outcome);
  const label=d.label(outcome==='lostAfterCommit'?'unknown':'uncertain');
  await expect(d.notice).toHaveText(label);
  await expect.poll(async()=>(await d.counts()).read).toBeGreaterThan(initial);
  await expect(d.send).toBeEnabled(); await expect(d.retry).toHaveCount(0);
  expect(await d.picker()).toBe(8); await expect(d.notice).toHaveText(label);
  expect(await d.counts()).toMatchObject({reset:1,retry:0,targets:[9]}); await d.retained();
});

test('Z72 unrelated localized errors cannot assert success',async({page})=>{
  const d=await desktop(page); await d.reset('foreignLabel'); await expect(d.notice).toHaveText(d.label('unknown'));
  expect(await d.picker()).toBe(7); await d.retained();
});

test('Z72 old generated file controls are disabled even after a language change',async({page})=>{
  const d=await desktop(page); await d.reset('success'); await expect(d.notice).toHaveText(d.label('success'));
  await d.call('ready'); await expect(d.send).toBeEnabled();
  const old=d.chat.locator('[data-id^="image-result-"] button.file-ref,[data-id^="image-result-"] button.chat-image-preview');
  await expect(old).toHaveCount(2);
  const enabled=()=>old.evaluateAll(rows=>rows.filter(el=>!el.hasAttribute('disabled')).length);
  expect.soft(await enabled()).toBe(0);
  await page.locator('.gear-anchor > button').press('Enter'); await page.locator('[data-menu=settings]').press('Space');
  await page.locator('[data-preference=language]').selectOption('fr'); await page.keyboard.press('Escape');
  await expect(d.chat.locator('html')).toHaveAttribute('lang','fr');
  expect(await enabled()).toBe(0); await d.retained();
});

test('Z72 pending reset follows the active language without taking focus',async({page})=>{
  const d=await desktop(page); await d.reset('uncertain',true);
  await page.locator('.gear-anchor > button').press('Enter'); await page.locator('[data-menu=settings]').press('Space');
  const picker=page.locator('[data-preference=language]'); await picker.selectOption('de'); await picker.focus();
  await d.call('release'); await expect(d.retry).toHaveCount(1); await expect(picker).toBeFocused();
  for(const lang of Object.keys(languages) as Language[]) {
    await picker.selectOption(lang); await expect(page.locator('html')).toHaveAttribute('lang',lang);
    expect.soft(await d.notice.textContent()).toBe(translator(lang)(notices.uncertain));
  }
  await page.keyboard.press('Escape'); await d.retained(); expect(await d.counts()).toMatchObject({reset:1,retry:0});
});

for(const language of Object.keys(languages) as Language[]) test(`Z72 layout menu, status and retry ${language}`,async({page},info)=>{
  const d=await desktop(page,language);
  const samples=[];
  for(const width of [760,320]) for(const theme of ['light','dark'] as const) {
    const first=width===760 && theme==='light';
    await page.setViewportSize({width:width===760?1310:320,height:880}); await page.emulateMedia({colorScheme:theme});
    await expect(d.chat.locator('html')).toHaveAttribute('data-theme',theme);
    await expect(d.chat.locator('html')).toHaveAttribute('lang',language);
    await expect.poll(()=>page.locator('.layout-notice').evaluate(el=>el.clientWidth)).toBe(width);
    const shot=language==='de' && ((width===320&&theme==='light') || (width===760&&theme==='dark'));
    const style=(el:Element)=>{const c=getComputedStyle(el);return [el.clientHeight,c.fontSize,c.lineHeight,c.padding,c.borderTopWidth,c.alignItems,c.gap,c.color];};
    await d.trigger.hover(); await d.trigger.press('Enter'); await expect(d.trigger).toHaveAccessibleName(d.t('聊天菜单'));
    await d.resetButton.hover(); await d.resetButton.focus(); await expect(d.resetButton).toBeInViewport({ratio:1});
    const menu=await d.resetButton.evaluate(style); const adjacent=await d.menu.getByRole('button',{name:d.t('导出 Markdown')}).evaluate(style);
    if(shot) await d.menu.screenshot({path:info.outputPath(`menu-${width}.png`)});
    await page.keyboard.press('Escape'); await expect(d.trigger).toBeFocused();
    const normal=await page.locator('.layout-notice').evaluate(style);
    await d.reset('rejected'); await expect(d.notice).not.toContainText('CLI');
    const rejected=await d.notice.textContent();
    await d.reset('committed'); await expect(d.notice).not.toContainText('CLI');
    const committed=await d.notice.textContent(); await expect(d.notice).toHaveAttribute('title',committed!);
    await d.notice.hover(); const status=await page.locator('.layout-notice').evaluate(style);
    const clipped=await d.notice.evaluate(el=>el.scrollWidth>el.clientWidth);
    if(shot) await page.locator('.layout-notice').screenshot({path:info.outputPath(`notice-${width}.png`)});
    const overflow=Math.max(await page.evaluate(()=>document.documentElement.scrollWidth-innerWidth),
      await d.chat.locator('html,[data-chat-view]').evaluateAll(els=>Math.max(...els.map(el=>el.scrollWidth-el.clientWidth))));
    if(width===320) await page.getByRole('button',{name:d.t('展开左栏')}).click();
    await expect(d.retry).toBeVisible(); await d.retry.hover(); await d.retry.focus();
    await expect(d.retry).toHaveAccessibleName(d.t('重试{area}',{area:d.t('主工作区')}));
    await expect(d.retry).toBeInViewport({ratio:1}); const retry=await d.retry.evaluate(style);
    if(shot) await page.locator('.area-row:has(.retry)').screenshot({path:info.outputPath(`retry-${width}.png`)});
    const expected=first?1:samples.length+1;
    expect((await d.counts()).retry).toBe(expected-1);
    await d.retry.press('Enter'); await expect(d.retry).toHaveCount(0); await expect(d.send).toBeEnabled();
    if(width===320) await page.keyboard.press('Escape');
    await d.retained();
    samples.push({width,theme,language,menu,adjacent,normal,status,retry,overflow,clipped});
    console.log('Z72:'+JSON.stringify(samples.at(-1)));
    expect.soft(rejected).toBe(d.label('rejected')); expect.soft(committed).toBe(d.label('committed'));
    expect.soft(clipped).toBe(false);
    expect(overflow).toBeLessThanOrEqual(1); expect(normal).toEqual(status); expect(menu.slice(1,7)).toEqual(adjacent.slice(1,7));
  }
  expect(await d.counts()).toMatchObject({reset:8,retry:4,writes:0});
});

// Same request, same wire result. Only the poll order differs. The early
// return for 0/8 currently leaves the normal CLI notice rather than 'unknown'.
for (const reply of [0,8,9,11] as const) for (const pollFirst of [false,true]) {
  test(`S-3 reset reply ${reply} with ${pollFirst?'newer':'original'} runtime`,async({page})=>{
    const d=await desktop(page), initial=await d.counts();
    const normal=await d.notice.textContent();
    expect(normal).toContain('CLI');
    await d.reset(reply===11?'success':reply,true);
    expect(await d.counts()).toMatchObject({reset:1,targets:[9],replies:[]});
    if(pollFirst) {
      await d.call('later');
      await expect.poll(async()=>(await d.counts()).read).toBeGreaterThan(initial.read);
      expect(await d.picker()).toBe(10);
    }
    const before=await d.counts();
    // Reopen before release: the export item becomes enabled in finally,
    // so an unchanged notice cannot pass while the promise is still pending.
    await d.trigger.press('Enter');
    const download=d.menu.getByRole('button',{name:d.t('导出 Markdown')});
    await expect(download).toBeDisabled();await expect(d.resetButton).toBeDisabled();
    await d.call('release');await expect(download).toBeEnabled();
    await page.keyboard.press('Escape');await expect(d.trigger).toBeFocused();
    const accept=!pollFirst && reply===11;
    const expected=accept?'success':!pollFirst && reply===9?'unknown':'normal';
    const status=expected==='normal'?normal!:d.label(expected);
    await expect(d.notice).toHaveText(status);await expect(d.notice).toHaveAttribute('title',status);
    if(accept) {
      await expect(d.send).toBeDisabled();await d.call('ready');
    }
    await expect(d.send).toBeEnabled();await expect(d.retry).toHaveCount(0);
    const context=await d.picker();expect(context).toBe(pollFirst?10:accept?8:7);
    await d.retained();await expect(d.notice).toHaveText(status);
    const after=await d.counts();
    if(!accept) expect(after.read).toBe(before.read);
    expect(after).toMatchObject({reset:1,targets:[9],replies:[reply],retry:0,writes:0});
    console.log('S3:'+JSON.stringify({reply,pollFirst,context,notice:expected,reset:after.reset,retry:after.retry,writes:after.writes}));
  });
}

test('S-3 low reset reply after an area switch cannot change the peer or replay on return',async({page})=>{
  const d=await desktop(page);
  await d.reset(8,true);expect(await d.counts()).toMatchObject({reset:1,targets:[9],replies:[]});
  await page.locator('[data-area=parallel]').click();
  await expect(page.locator('.chat-mount')).toHaveAttribute('data-target',/:parallel$/);
  await expect(d.chat.locator('[data-cli-input]')).toBeVisible();await expect(d.input).toHaveValue('');
  await d.input.fill('peer draft');await expect(d.send).toBeEnabled();
  const peer=await d.notice.textContent();expect(peer).toContain('CLI');
  await d.call('release');await expect.poll(async()=>(await d.counts()).replies).toEqual([8]);
  await expect(d.input).toBeFocused();expect(await d.picker()).toBe(8);
  await expect(d.notice).toHaveText(peer!);await expect(d.input).toHaveValue('peer draft');
  await expect(d.chat.locator('[data-id=history],.attachment-pill')).toHaveCount(0);
  await expect(d.send).toBeEnabled();await expect(d.retry).toHaveCount(0);
  await page.locator('[data-area=main]').click();await d.retained();
  expect(await d.picker()).toBe(7);await expect(d.notice).toContainText('CLI');
  expect(await d.counts()).toMatchObject({reset:1,targets:[9],replies:[8],retry:0,writes:0});
});
