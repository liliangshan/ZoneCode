import { test, expect, type Page } from '@playwright/test';

async function open(page:Page, browser=true) {
  const errors: string[]=[];
  page.on('pageerror',e=>errors.push(e.message));
  page.on('request',r=>{if (/^https?:/.test(r.url()) && new URL(r.url()).hostname!=='127.0.0.1') errors.push('remote request');});
  await page.addInitScript(browser=>{
    if(window!==top)return;
    let report={coreVersion:'1.61.1',chromium:'149.0.7827.55',components:['2.1.141','22.22.0','10.9.4'],browser:browser?{name:'WebKit',version:'21621.4.3.11.5'}:null,updated:false};
    let resolve:()=>void;let channel:any;
    const fixture={reads:0,updates:0,windows:0,fail:false,missing:false,
      progress:(value:unknown)=>channel.onmessage(value),done:()=>resolve()};
    Object.assign(window,{toolFixture:fixture,isTauri:true,__TAURI_INTERNALS__:{transformCallback:()=>1,unregisterCallback:()=>{},
      async invoke(command:string,args:any){
        if(command==='list_projects')return {projects:[],setup:{finished:true,region:'china'}};
        if(command==='load_preferences')return null;
        if(command==='list_providers')return [];
        if(command==='runtime_versions'){
          fixture.reads++;
          return {...report,updated:false,components:fixture.missing?[null,'22.22.0','10.9.4']:report.components};
        }
        if(command==='test_chromium_window'){
          if(Object.keys(args ?? {}).length)throw Error('unexpected browser input');
          fixture.windows++;
          if(fixture.fail)throw 'internal error';
          await new Promise<void>(r=>{resolve=r;});return;
        }
        if(command==='update_environment'){
          if(Object.keys(args).join()!=='progress')throw Error('unexpected options');
          fixture.updates++;channel=args.progress;
          if(fixture.fail)throw '组件更新失败，请检查网络后重试。';
          await new Promise<void>(r=>{resolve=r;});
          const updated=report.components[0]!=='2.1.345';
          report={...report,components:['2.1.345','22.24.0','10.9.9'],updated};
          return report;
        }
        throw Error('unexpected command');
      },
    }});
  },browser);
  await page.setViewportSize({width:1040,height:790});await page.emulateMedia({colorScheme:'dark'});await page.goto('/');
  const settings=async()=>{await page.locator('.gear-anchor > button').click();await page.locator('[data-menu=settings]').click();};
  await settings();await page.locator('[data-category=runtime]').click();
  const card=page.locator('.runtime-tools');
  await card.scrollIntoViewIfNeeded();
  const row=(kind:string)=>card.locator(`[data-runtime=${kind}]`);
  const check=card.getByRole('button',{name:'检查更新'});
  const calls=()=>page.evaluate(()=>Reflect.get(window,'toolFixture').updates);
  const send=(value:object)=>page.evaluate(v=>Reflect.get(window,'toolFixture').progress(v),value);
  const done=()=>page.evaluate(()=>Reflect.get(window,'toolFixture').done());
  return {card,row,check,calls,send,done,settings,errors};
}

test('Tool versions: offline view, update once across remounts, progress and current release',async({page},info)=>{
  const {card,row,check,calls,send,done,settings,errors}=await open(page);
  await expect(row('cli')).toContainText('2.1.141');await expect(row('node')).toContainText('22.22.0');await expect(row('npx')).toContainText('10.9.4');
  await expect(row('chromium')).toContainText('149.0.7827.55');await expect(row('core')).toContainText('1.61.1');
  await expect(row('browser')).toContainText('WebKit');await expect(row('browser')).toContainText('21621.4.3.11.5');
  expect(await calls()).toBe(0);await check.hover();
  if(info.project.name==='chromium')await page.screenshot({path:info.outputPath('versions.png')});
  await check.click();await expect(check).toBeDisabled();await expect(card.getByRole('status')).toContainText('正在检查更新');
  await send({phase:'downloading',component:'node',received:24567890});await expect(card.getByRole('status')).toContainText('Node.js · 24.6 MB');
  await expect(card.getByRole('button',{name:'准备本地环境'})).toBeDisabled();
  await page.keyboard.press('Escape');await expect(card).toHaveCount(0);await settings();await page.locator('[data-category=runtime]').click();await card.scrollIntoViewIfNeeded();
  await expect(card.getByRole('status')).toContainText('24.6 MB');expect(await calls()).toBe(1);
  await send({phase:'verifying'});await expect(card.getByRole('status')).toContainText('正在校验并安装');await done();
  await expect(row('cli')).toContainText('2.1.345');await expect(row('node')).toContainText('22.24.0');await expect(row('npx')).toContainText('10.9.9');
  await expect(row('chromium')).toContainText('149.0.7827.55');await expect(row('core')).toContainText('1.61.1');
  await expect(card.getByRole('status')).toContainText('组件已更新');await check.hover();
  if(info.project.name==='chromium')await page.screenshot({path:info.outputPath('updated.png')});
  await check.click();await expect.poll(calls).toBe(2);await done();await expect(card.getByRole('status')).toContainText('已是最新兼容版本');
  expect(errors).toEqual([]);
});

test('Chromium check: explicit click opens only one window; no downloads or updates',async({page},info)=>{
  const {card,check,done,calls,errors}=await open(page);
  const testWindow=card.getByRole('button',{name:'测试浏览器窗口'});
  const windows=()=>page.evaluate(()=>Reflect.get(window,'toolFixture').windows);
  await expect(testWindow).toBeEnabled();expect(await windows()).toBe(0);
  await testWindow.hover();await testWindow.click();
  await expect(card.getByRole('status')).toContainText('5 秒');await expect(check).toBeDisabled();
  await expect(testWindow).toBeDisabled();expect(await windows()).toBe(1);
  await done();await expect(card.getByRole('status')).toHaveText('Chromium 窗口测试通过。');
  await page.setViewportSize({width:320,height:740});await page.emulateMedia({colorScheme:'light'});
  await testWindow.scrollIntoViewIfNeeded();await testWindow.hover();
  expect(await card.evaluate(el=>el.scrollWidth-el.clientWidth)).toBeLessThanOrEqual(1);
  await page.screenshot({path:info.outputPath('window-check.png')});
  await page.evaluate(()=>{Reflect.get(window,'toolFixture').fail=true;});await testWindow.click();
  await expect(card.getByRole('alert')).toContainText('Chromium 启动检测失败');await expect(testWindow).toBeEnabled();
  expect(await windows()).toBe(2);expect(await calls()).toBe(0);expect(errors).toEqual([]);
});

test('Tool versions: no browser, rejected upgrade, missing installation, narrow layout',async({page},info)=>{
  const {card,row,check,calls,errors}=await open(page,false);
  await expect(check).toBeEnabled();await expect(row('browser')).toHaveCount(0);
  await page.setViewportSize({width:320,height:690});await page.emulateMedia({colorScheme:'light'});
  await page.evaluate(()=>{Reflect.get(window,'toolFixture').fail=true;});
  await check.click();await expect(card.getByRole('alert')).toHaveCount(1);await expect(card.getByRole('alert')).toContainText('检查网络');
  await expect(row('cli')).toContainText('2.1.141');await expect(check).toBeEnabled();await card.scrollIntoViewIfNeeded();
  expect(await card.evaluate(el=>el.scrollWidth-el.clientWidth)).toBeLessThanOrEqual(1);await expect(check).toBeInViewport();
  if(info.project.name==='chromium')await page.screenshot({path:info.outputPath('narrow.png')});
  await page.evaluate(()=>{Reflect.get(window,'toolFixture').missing=true;});
  await page.locator('[data-category=shortcuts]').click();await page.locator('[data-category=runtime]').click();await card.scrollIntoViewIfNeeded();
  await expect(row('cli')).toContainText('待安装');await expect(check).toBeDisabled();expect(await calls()).toBe(1);
  await card.getByRole('button',{name:'准备本地环境'}).click();await expect(page.locator('dialog.onboarding')).toBeVisible();expect(errors).toEqual([]);
});

/** Fake clock and IPC. The renderer itself must never contact a registry. */
async function workspace(page:Page, options:{language?:string;theme?:string;locked?:boolean;finished?:boolean}={}) {
  const errors:string[]=[];
  page.on('pageerror',e=>errors.push(e.message));
  page.on('request',r=>{if(/^https?:/.test(r.url())&&new URL(r.url()).hostname!=='127.0.0.1')errors.push('remote request');});
  await page.clock.install();
  await page.addInitScript(({language,theme,locked,finished})=>{
    if(window!==top)return;
    const latest=['2.1.352','22.24.0','10.9.9'];let installed=['2.1.141','22.22.0','10.9.4'];
    const fixture:any={checks:0,updates:0,result:[...latest],fail:false};
    Object.assign(window,{updateFixture:fixture,isTauri:true,__TAURI_INTERNALS__:{transformCallback:()=>1,unregisterCallback:()=>{},
      async invoke(command:string,args:any){
        if(command==='list_projects')return {projects:[{projectId:'11111111-1111-4111-8111-111111111111',state:'open',displayName:'河畔网站',path:'/demo/site'}],
          setup:{finished:finished!==false,region:'china'},...(locked?{vault:'locked'}:{})};
        if(command==='load_preferences')return language||theme?{schemaVersion:1,theme:theme??'system',language:language??null,size:'normal',uiFont:'system',chatFont:'inherit',
          startup:false,finished:false,question:false,authorization:false,shortcuts:{}}:null;
        if(command==='list_providers'||command==='runtime_states')return [];
        if(command==='load_area')return {...args,state:'open',messages:[],draft:{text:'',attachments:[]},queue:{queueId:'22222222-2222-4222-8222-222222222222',version:1,paused:null,items:[]}};
        if(command==='list_files' && args.path==='')return [{name:'index.html',directory:false}];
        if(command==='preview_action')return;
        if(command==='runtime_versions')return {coreVersion:'1.61.1',chromium:'149.0.7827.55',components:installed,browser:null,updated:false};
        if(command==='check_environment_updates'){fixture.checks++;if(fixture.fail)throw 'offline';return fixture.result;}
        if(command==='update_environment'){
          fixture.updates++;fixture.progress=(v:unknown)=>args.progress.onmessage(v);
          await new Promise<void>(r=>{fixture.done=r;});
          installed=latest;return {coreVersion:'1.61.1',chromium:'149.0.7827.55',components:installed,browser:null,updated:true};
        }
        throw Error('unexpected command');
      }}});
  },options);
  await page.setViewportSize({width:1280,height:760});await page.goto('/');
  // The timer starts on mount; advancing the clock any earlier would skip it.
  await page.locator('.gear-anchor').waitFor();
  const notice=page.locator('.runtime-notice');
  const fixture=(key:string)=>page.evaluate(k=>Reflect.get(window,'updateFixture')[k],key);
  const gearDot=page.locator('.gear-anchor .update-dot');
  return {notice,fixture,gearDot,errors};
}

test('Update prompt: delayed check, right panel, settings page, progress and completion',async({page},info)=>{
  const {notice,fixture,gearDot,errors}=await workspace(page);
  await page.locator('[data-area=main]').first().click();await expect(page.locator('.inspector')).toBeVisible();
  await page.clock.runFor(9000);expect(await fixture('checks')).toBe(0);await expect(notice).toHaveCount(0);
  await page.clock.runFor(1500);await expect(notice).toContainText('Claude Code CLI 2.1.352');expect(await fixture('checks')).toBe(1);
  await expect(gearDot).toHaveCount(0);
  const [foot,box]=[await page.locator('.sidebar-foot').boundingBox(),await notice.boundingBox()];
  expect(Math.abs(foot!.y-box!.y)).toBeLessThanOrEqual(1);expect(Math.abs(foot!.y+foot!.height-box!.y-box!.height)).toBeLessThanOrEqual(1);
  // A native page covers its slot exactly. The prompt stays in the overview, and the dot takes over on another tab.
  await page.getByRole('treeitem',{name:'index.html',exact:true}).click();
  await expect(page.locator('.source-view .preview-slot')).toHaveAttribute('aria-busy','false');
  const [slot,side]=[await page.locator('.preview-slot').boundingBox(),await page.locator('.inspector').boundingBox()];
  expect(slot!.height).toBeGreaterThan(200);expect(slot!.y+slot!.height).toBeLessThanOrEqual(side!.y+side!.height);
  await expect(notice).toBeHidden();await expect(gearDot).toBeVisible();
  if(info.project.name==='chromium')await page.screenshot({path:info.outputPath('preview.png')});
  await page.getByRole('button',{name:'关闭标签 · index.html',exact:true}).click(); await expect(page.getByRole('tab',{name:'文件目录',exact:true})).toHaveAttribute('aria-selected','true');
  await expect(gearDot).toHaveCount(0);await notice.locator('.runtime-notice-open').hover();
  if(info.project.name==='chromium')await page.screenshot({path:info.outputPath('prompt.png')});
  await notice.locator('.runtime-notice-open').click();
  const card=page.locator('.runtime-tools');await expect(page.locator('[data-category=runtime]')).toHaveAttribute('aria-current','page');
  await expect(card.locator('[data-runtime=cli]')).toContainText('2.1.141 → 2.1.352');expect(await fixture('updates')).toBe(0);
  await expect(page.locator('.settings-content')).toContainText('仅获取版本信息');
  if(info.project.name==='chromium')await page.screenshot({path:info.outputPath('page.png')});
  await card.getByRole('button',{name:'检查更新'}).click();
  await page.evaluate(()=>Reflect.get(window,'updateFixture').progress({phase:'downloading',component:'node',received:24567890}));
  await page.keyboard.press('Escape');await expect(notice).toContainText('24.6 MB');await expect(notice.getByRole('button',{name:'稍后'})).toHaveCount(0);
  await page.evaluate(()=>Reflect.get(window,'updateFixture').done());
  await expect(notice).toHaveCount(0);await expect(gearDot).toHaveCount(0);
  // Later openings start at General again.
  await page.locator('.gear-anchor > button').click();await page.locator('[data-menu=settings]').click();
  await expect(page.locator('[data-category=general]')).toHaveAttribute('aria-current','page');
  expect(errors).toEqual([]);
});

test('Update prompt: Later, reload, a newer version, hidden panel and offline checks',async({page})=>{
  const {notice,fixture,gearDot,errors}=await workspace(page);
  await page.clock.runFor(10500);await expect(gearDot).toBeVisible();await expect(notice).toHaveCount(0);
  await page.locator('[data-area=main]').first().click();await expect(notice).toBeVisible();await expect(gearDot).toHaveCount(0);
  await page.getByRole('button',{name:'收起右栏'}).click();await expect(notice).toBeHidden();await expect(gearDot).toBeVisible();
  await page.reload();await page.locator('[data-area=main]').first().click();await page.clock.runFor(10500);
  await notice.getByRole('button',{name:'稍后'}).click();await expect(notice).toHaveCount(0);await expect(gearDot).toBeVisible();
  await page.reload();await page.locator('[data-area=main]').first().click();await page.clock.runFor(10500);
  await expect(gearDot).toBeVisible();await expect(notice).toHaveCount(0);
  await page.evaluate(()=>{Reflect.get(window,'updateFixture').fail=true;});
  await page.clock.fastForward(24*3600_000);await expect.poll(()=>fixture('checks')).toBe(2);await expect(gearDot).toBeVisible();
  await page.evaluate(()=>{const f=Reflect.get(window,'updateFixture');f.fail=false;f.result=['2.1.360',null,null];});
  await page.clock.fastForward(24*3600_000);await expect(notice).toContainText('2.1.360');await expect(notice).not.toContainText('Node.js');
  await page.evaluate(()=>{Reflect.get(window,'updateFixture').result=[null,null,null];});
  await page.clock.fastForward(24*3600_000);await expect(notice).toHaveCount(0);await expect(gearDot).toHaveCount(0);
  expect(errors).toEqual([]);
});

for(const [name,options] of [['locked vault',{locked:true}],['unfinished setup',{finished:false}]] as const)
  test(`Update prompt: no check with ${name}`,async({page})=>{
    const {fixture}=await workspace(page,options);
    await page.clock.runFor(30_000);expect(await fixture('checks')).toBe(0);
  });

for(const [language,theme] of [['de','dark'],['fr','light']] as const)
  test(`Update prompt: narrow drawer in ${language} ${theme}`,async({page},info)=>{
    const {notice,errors}=await workspace(page,{language,theme});
    await page.locator('[data-area=main]').first().click();await page.clock.runFor(10500);
    await page.setViewportSize({width:320,height:480});
    await page.locator('.history-actions > button').click();await page.locator('.history-menu .nav-button').nth(1).click();await expect(notice).toBeInViewport({ratio:1});
    expect(await notice.evaluate(el=>el.scrollWidth-el.clientWidth)).toBeLessThanOrEqual(1);
    expect(await page.locator('.inspector').evaluate(el=>el.scrollWidth-el.clientWidth)).toBeLessThanOrEqual(1);
    await notice.locator('button').last().focus();
    await page.screenshot({path:info.outputPath('narrow.png')});
    await notice.locator('.runtime-notice-open').click();
    await expect(page.locator('[data-category=runtime]')).toBeInViewport({ratio:1});
    expect(await page.locator('.settings-content').evaluate(el=>el.scrollWidth-el.clientWidth)).toBeLessThanOrEqual(1);
    await page.screenshot({path:info.outputPath('narrow-page.png')});
    expect(errors).toEqual([]);
  });
