import { test, expect, type Page } from '@playwright/test';

async function open(page:Page, browser=true) {
  const errors: string[]=[];
  page.on('pageerror',e=>errors.push(e.message));
  page.on('request',r=>{if (/^https?:/.test(r.url()) && new URL(r.url()).hostname!=='127.0.0.1') errors.push('remote request');});
  await page.addInitScript(browser=>{
    if(window!==top)return;
    let report={components:['2.1.141','22.22.0','10.9.4'],browser:browser?{name:'WebKit',version:'21621.4.3.11.5'}:null,updated:false};
    let resolve:()=>void;let channel:any;
    const fixture={reads:0,updates:0,fail:false,missing:false,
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
  await settings();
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
  await expect(row('browser')).toContainText('WebKit');await expect(row('browser')).toContainText('21621.4.3.11.5');
  expect(await calls()).toBe(0);await check.hover();
  if(info.project.name==='chromium')await page.screenshot({path:info.outputPath('versions.png')});
  await check.click();await expect(check).toBeDisabled();await expect(card.getByRole('status')).toContainText('正在检查更新');
  await send({phase:'downloading',component:'node',received:24567890});await expect(card.getByRole('status')).toContainText('Node.js · 24.6 MB');
  await expect(card.getByRole('button',{name:'准备本地环境'})).toBeDisabled();
  await page.keyboard.press('Escape');await expect(card).toHaveCount(0);await settings();await card.scrollIntoViewIfNeeded();
  await expect(card.getByRole('status')).toContainText('24.6 MB');expect(await calls()).toBe(1);
  await send({phase:'verifying'});await expect(card.getByRole('status')).toContainText('正在校验并安装');await done();
  await expect(row('cli')).toContainText('2.1.345');await expect(row('node')).toContainText('22.24.0');await expect(row('npx')).toContainText('10.9.9');
  await expect(card.getByRole('status')).toContainText('组件已更新');await check.hover();
  if(info.project.name==='chromium')await page.screenshot({path:info.outputPath('updated.png')});
  await check.click();await expect.poll(calls).toBe(2);await done();await expect(card.getByRole('status')).toContainText('已是最新兼容版本');
  expect(errors).toEqual([]);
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
  await page.locator('[data-category=shortcuts]').click();await page.locator('[data-category=general]').click();await card.scrollIntoViewIfNeeded();
  await expect(row('cli')).toContainText('待安装');await expect(check).toBeDisabled();expect(await calls()).toBe(1);
  await card.getByRole('button',{name:'准备本地环境'}).click();await expect(page.locator('dialog.onboarding')).toBeVisible();expect(errors).toEqual([]);
});
