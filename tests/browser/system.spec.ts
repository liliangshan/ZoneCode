import { test, expect, type Page } from '@playwright/test';

/** Only the transport is simulated. Keyboard, history navigation, settings and focus are real DOM operations. */
async function desktop(page: Page) {
  await page.addInitScript(() => {
    if (window !== top) return;
    const ids = [crypto.randomUUID(),crypto.randomUUID(),crypto.randomUUID()];
    const runs = [crypto.randomUUID(),crypto.randomUUID(),crypto.randomUUID()];
    const projects = ids.map((projectId,i) => ({ projectId, state: i===2?'archived':'open',
      displayName: i===0?'Alpha':i===1?'Beta':'长项目名称'.repeat(12),path:`/example/${i}/site`,
      runtimes: i===2?[]:['main','parallel'].map((chatArea,j)=>({projectId,chatArea,generation:j+1,executionReady:true,
        pid:510+i*2+j,cwd:`/example/${i}/site`,status:'idle',failure:null})) }));
    const calls: string[] = [], preferences: boolean[][] = [];
    let events: any, exportCount = 0;
    let rows = [{kind:'question',at:1700000000,chatArea:'main'},{kind:'failed',at:1700000001,chatArea:'parallel'}];
    Object.assign(window, {isTauri:true,fixture:{calls,preferences,
      addTodoError:()=>rows.push({kind:'todoSaveError',at:1700000002,chatArea:'main'}),
      open:(i:number,chatArea:string,kind:string)=>events.onmessage({type:'open',notice:{projectId:ids[i],chatArea,executionId:runs[i],kind}}),
      fail:()=>events.onmessage({type:'unavailable'})}, __TAURI_INTERNALS__:{transformCallback:()=>1, unregisterCallback:()=>{},
      async invoke(cmd:string,args:any) {
        if (cmd==='runtime_states') return projects.flatMap(p=>p.runtimes);
        if (cmd==='runtime_versions') return {coreVersion:'1.61.1',chromium:'149.0.7827.55',components:['2.1.141','22.22.0','10.9.4'],browser:null,updated:false};
        if (cmd==='load_preferences') return null;
        if (cmd==='list_projects') return {setup:{finished:true},projects,systemEvents:true};
        if (cmd==='list_providers') return [];
        if (cmd==='watch_system') {events=args.events; return;}
        if (cmd==='watch_browser') return;
        if (cmd==='save_preferences') {const p=args.preferences; preferences.push([p.finished,p.question,p.authorization]);return;}
        if (cmd==='diagnostics') {
          calls.push(args.operation);
          if (args.operation==='export') { if (!exportCount++) throw 'private path'; return null; }
          if (args.operation==='clear') rows=[];
          return rows;
        }
        if (cmd==='load_area') {
          const i=ids.indexOf(args.projectId), state=projects[i]!.state;
          calls.push(`read:${i}:${args.chatArea}`);
          const id=`cli-reply-${runs[i]}`;
          const messages=[{ id,role:'assistant',createdAt:1,segments:[{id:'body',kind:'text',text:`记录 ${i} · ${args.chatArea}`}] }];
          return {...args,state,messages,...(state==='open'?{draft:{text:'',attachments:[]},queue:{queueId:runs[i],version:1,paused:null,items:[]}}:{})};
        }
        calls.push('unexpected:'+cmd);throw 'unexpected';
      },
    }});
  });
  await page.setViewportSize({width:1130,height:800}); await page.goto('/');
  await page.locator('[data-area=main]').first().click();
  const chat = page.frameLocator('iframe'); await expect(chat.locator('[data-role=messages]')).toContainText('记录 0');
  const calls = () => page.evaluate(()=>Reflect.get(window,'fixture').calls as string[]);
  const open = (i:number,area:string,kind:string) => page.evaluate(args=>Reflect.get(window,'fixture').open(...args),[i,area,kind]);
  return {calls, open, chat, modal:page.locator('.settings-dialog')};
}

test('Notifications select the execution, defer during settings, and never restore an archive',async({page},info)=>{
  const {calls,open,chat,modal}=await desktop(page);
  const match=chat.locator('[data-history-match]');
  await open(1,'parallel','question');await expect(match).toHaveText('记录 1 · parallel');
  await open(0,'main','authorization');await expect(match).toHaveText('记录 0 · main');
  await page.keyboard.press('Control+,');await expect(modal).toBeVisible();
  for(const name of ['任务结束','等待回答','等待授权','等待回答']) await modal.getByRole('switch',{name}).click();
  await expect.poll(()=>page.evaluate(()=>Reflect.get(window,'fixture').preferences)).toEqual([[true,false,false],[true,true,false],[true,true,true],[true,false,true]]);
  await open(2,'parallel','succeeded');await expect(modal).toBeVisible();await expect(match).toHaveText('记录 0 · main');
  await page.keyboard.press('Escape'); await expect(match).toHaveText('记录 2 · parallel');
  await expect(page.locator('.layout-notice')).toContainText('已归档');
  await expect(chat.locator('[data-role=composer-shell]')).toBeHidden();
  await expect(match).toBeFocused();
  await page.keyboard.press('Enter');
  await expect(page.locator('.restore-project')).toBeVisible();
  await page.keyboard.press('Control+.');await page.keyboard.press('Control+[');
  await expect(match).toHaveText('记录 2 · parallel');
  await page.screenshot({path:info.outputPath('archive.png')});
  expect(await calls()).toEqual(['read:0:main','read:1:parallel','read:0:main','read:2:parallel']);
  await page.evaluate(()=>{const f=Reflect.get(window,'fixture');f.fail();f.fail();});
  await expect(page.getByRole('alert')).toHaveCount(1);await expect(page.getByRole('alert')).toContainText('任务和记录不受影响');
});

test('Narrow archive notification keeps history visible and Enter cannot restore the project', async ({page}, info) => {
  const { open, chat, calls } = await desktop(page);
  await page.setViewportSize({ width: 320, height: 690 });
  await open(2, 'parallel', 'cancelled');
  const row = chat.locator('[data-history-match]');
  await expect(row).toHaveText('记录 2 · parallel');
  await expect(row).toBeFocused();
  await expect(row).toBeInViewport();
  await expect(page.locator('.drawer-shade')).toHaveCount(0);
  await page.keyboard.press('Enter');
  await expect(page.locator('.layout-notice')).toContainText('已归档');
  await expect(chat.locator('[data-role=composer-shell]')).toBeHidden();
  await page.screenshot({ path: info.outputPath('archive-narrow.png') });
  expect(await calls()).toEqual(['read:0:main','read:2:parallel']);
});

test('Z13 diagnostic for an unconfirmed todo save uses existing log rows',async({page},info)=>{
  const {modal,calls}=await desktop(page);
  await page.evaluate(()=>Reflect.get(window,'fixture').addTodoError());
  await page.keyboard.press('Control+,');await page.locator('[data-category=data]').click();
  const rows=modal.locator('.system-log p');await expect(rows).toHaveCount(3);
  await expect(rows.last()).toContainText('待办保存未确认');
  for(const width of [1130,320]){
    await page.setViewportSize({width,height:720});await rows.last().scrollIntoViewIfNeeded();await rows.last().hover();
    await expect(rows.last()).toBeInViewport();expect(await modal.locator('.settings-content').evaluate(el=>el.scrollWidth-el.clientWidth)).toBeLessThanOrEqual(1);
  }
  if(info.project.name==='chromium')await page.screenshot({path:info.outputPath('todo-log.png')});
  await page.keyboard.press('Escape');await expect(modal).not.toBeVisible();expect(await calls()).toEqual(['read:0:main','read']);
});

test('Data and logs: CLI states, failed export, cancel, narrow confirmation and chat preservation',async({page},info)=>{
  const {calls,chat,modal}=await desktop(page);
  await page.emulateMedia({colorScheme:'dark'});
  await page.keyboard.press('Control+,');await expect(modal).toBeVisible();
  await page.locator('[data-category=general]').hover();await modal.screenshot({path:info.outputPath('reference.png')});
  await page.locator('[data-category=shortcuts]').click(); await expect(modal).toContainText('停止当前任务');
  await modal.screenshot({path:info.outputPath('keys.png')});
  await page.locator('[data-category=data]').click();
  await expect(modal).toContainText('PID 513');await expect(modal.locator('.system-log p')).toHaveCount(2);
  const action = (name:string)=>modal.getByRole('button',{name,exact:true});
  await action('脱敏导出').hover();await modal.screenshot({path:info.outputPath('data.png')});await action('脱敏导出').click();
  await expect(modal.getByRole('alert')).toHaveCount(1);await expect(modal.getByRole('alert')).toContainText('原日志已保留');
  await expect(modal).not.toContainText('private path');await expect(modal.locator('.system-log p')).toHaveCount(2);
  await page.setViewportSize({width:320,height:690});await page.emulateMedia({colorScheme:'light'});
  await modal.getByRole('alert').scrollIntoViewIfNeeded();await page.screenshot({path:info.outputPath('narrow.png')});
  expect(await modal.locator('.settings-content').evaluate(e=>e.scrollWidth-e.clientWidth)).toBeLessThanOrEqual(1);
  await action('脱敏导出').click();await expect(modal.getByRole('alert')).toHaveCount(0);await expect(modal).not.toContainText('日志已导出');
  await action('清理日志').click();await action('取消').click();await expect(modal.locator('.system-log p')).toHaveCount(2);
  await action('清理日志').click();await action('确认清理').click();await expect(modal).toContainText('聊天记录已保留');
  await expect(modal.locator('.system-log')).toHaveCount(0);await page.keyboard.press('Escape');
  await expect(chat.locator('[data-role=messages]')).toContainText('记录 0 · main');
  expect(await calls()).toEqual(['read:0:main','read','export','export','clear']);
});

test('Keyboard from composer stops only one area; search and dialogs do not forward commands',async({page})=>{
  await page.setViewportSize({width:1300,height:810});await page.clock.install();await page.goto('/');
  const pick = async (i:number)=>{
    await page.locator('.project-open .nav-button').click(); await page.locator('dialog .dialog-row').nth(i).click();
    await expect(page.frameLocator('iframe').locator('html')).toHaveAttribute('lang','zh-cn');
  };
  await pick(0); await pick(1);
  const chat=page.frameLocator('iframe');const draft=chat.locator('[data-role=composer]');
  const running=chat.locator('[data-state=running]');const selected=page.locator('.destination');
  await draft.fill('主区保留');await draft.press('Enter');await expect(running).toContainText('主区保留');
  await draft.press('Control+[');await expect(selected.locator('.area-symbol')).toHaveAccessibleName('并行任务区');
  await expect(selected.locator('strong')).toHaveText('新会话');
  await expect(chat.locator('[data-role=messages]')).toContainText('在并行任务区中输入任务');
  await draft.fill('只停止并行区');await draft.press('Enter');await expect(running).toContainText('只停止并行区');
  const search=page.getByRole('textbox',{name:'搜索项目'});await search.click();
  await search.press('Control+.');await expect(running).toBeVisible();await search.press('Escape');
  await draft.press('Control+,');await expect(page.locator('.settings-dialog')).toBeVisible();
  await page.keyboard.press('Control+.');await page.keyboard.press('Escape');await expect(running).toBeVisible();
  await draft.press('Control+.');await expect(running).toHaveCount(0);await expect(chat.locator('[data-role=assistant]')).toContainText('已停止');
  await draft.press('Control+[');await expect(running).toContainText('主区保留');
  await draft.press('Control+]');await expect(selected).toContainText('first/website');
  await expect(chat.locator('[data-role=messages]')).toContainText('在主工作区中输入任务');await expect(running).toHaveCount(0);
  await draft.press('Control+]');await expect(selected).toContainText('second/website');await expect(running).toContainText('主区保留');
});
