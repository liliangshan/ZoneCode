import { expect, test, type Page } from '@playwright/test';
import { languages, translator, type Language } from '../../src/i18n/index.ts';

async function setup(page: Page, language: Language = 'zh-cn', undelivered = false) {
  const errors: string[] = [];
  page.on('pageerror', e => errors.push(e.message));
  await page.addInitScript(({language,undelivered}) => {
    if (window !== top) return;
    const projectId = crypto.randomUUID(), long = '调整工作区工具栏的交互和布局'.repeat(12);
    const rows = ['核对图片生成与工具调用', '检查并行任务', long, '整理项目文档', '修复手机端导航', '添加模型选择'].map((summary,i) => ({
      id: crypto.randomUUID(), summary, lastModified: Date.now() - [0,0,1,4,14,65][i]! * 86400000, owner: ['main','parallel'][i] ?? null,
    }));
    const states = ['main','parallel'].map((chatArea,i) => ({ projectId,chatArea,conversationId:rows[i]!.id, generation: i+1, status:'idle',
      pid:100+i,cwd:'/fixture/test-code',queueVersion:1,contextLimit:1000000,compactAt:784000,executionReady:true }));
    const calls: any[] = [];
    const messages = new Map(rows.map(r => [r.id, r.summary]));
    const fixture = {calls, states, rows, fail: false, pause: false, undelivered, failTitle: false, reads: 0, slow: false, large: false};
    /** A result that waits for the account it belongs to. It is saved on this computer, so it is known without a login. */
    const office = {turn:1,revision:crypto.randomUUID(),email:null,route:null,expiresAt:null,computer:null,remote:'disconnected',checked:false,grants:{},problem:null,
      deliveries:undelivered ? {[projectId]:{waiting:0,issues:[{chatArea:'main',cause:'signedOut',standing:'needsReview',count:1,records:[{id:'waiting'}]}]}} : {}};
    Object.assign(window,{ isTauri:true, sessionsFixture:fixture, __TAURI_INTERNALS__: {
      transformCallback:()=>1,unregisterCallback:()=>{},
      async invoke(command:string,args:any) {
        if (command==='list_projects') return {office,conversationTitles:true,projects:[{projectId,displayName:'test-code',path:'/fixture/test-code',state:'open',runtimes:structuredClone(states)}],setup:{finished:true}};
        if (command==='list_files' && args.projectId===projectId && args.path==='') return [];
        if (command==='runtime_states') return structuredClone(states);
        if (command==='load_preferences') return {language};
        if (command==='list_providers') return [];
        if (command==='load_area') {
          const item=rows.find(r=>r.owner===args.chatArea)!;
          return {...args,state:'open',queue:{queueId:item.id,version:1,paused:null,items:[]},draft:{text:'',attachments:[]},
            messages:fixture.large && item.summary === 'restored' ? [...Array.from({length:7652}, (_,i) => ({id:`restored-${i}`,role:i%2?'assistant':'user',createdAt:item.lastModified,segments:[{id:'body',kind:'text',text:`question-${i}! `+'x'.repeat(1120)}]})),
              {id:'live',role:'user',createdAt:item.lastModified,segments:[{id:'body',kind:'text',text:'after-import'}]}] : messages.has(item.id) ? [{id:'u',role:'user',createdAt:item.lastModified,segments:[{id:'body',kind:'text',text:messages.get(item.id)}]},
              {id:'r',role:'assistant',createdAt:item.lastModified,segments:[{id:'body',kind:'text',text:'已核对。'}],usage:{input:10,output:8,cached:30,cacheWrite:0}}]:[],
            selection:{normal:null,taskFlow:null,compaction:null},policy:{reasoningEffort:'auto',permissionMode:'acceptEdits',autoCompact:false}};
        }
        if (command==='list_conversations' && args.projectId===projectId) {
          if (args.selectedOnly) fixture.reads++;
          return structuredClone(args.selectedOnly ? rows.filter(r=>r.owner) : rows);
        }
        if (command==='rename_conversation') {
          calls.push(args);
          const {target,title}=args;
          const state=states.find(s=>s.chatArea===target.chatArea)!;
          const row=rows.find(r=>r.owner===target.chatArea)!;
          if (fixture.failTitle || target.projectId!==projectId || target.generation!==state.generation || target.queueId!==row.id) throw 'private diagnostics';
          row.summary=title || messages.get(row.id) || '';
          return row.summary;
        }
        if (command==='list_external_chats' && args.projectId===projectId) {
          const {progress, ...rest} = args;
          calls.push({command,...rest});
          const row = {key:'synthetic',revision:'one',title:'fixture-'+'long'.repeat(23),modified:Date.now(),count:2,imported:false,resume:true,partial:false};
          if (!args.parent && fixture.slow) {
            progress.onmessage({done:1,total:3,percent:35,row});
            await new Promise(resolve => Object.assign(fixture,{finishScan:resolve}));
            progress.onmessage({done:2,total:3,percent:0,row:{...row,key:'late',title:'late'}});
            return {skipped:{limited:1,unrelated:2,unreadable:3,remaining:4},rows:[row,{...row,key:'late',title:'late'}]};
          }
          return {skipped:{},rows:args.parent?[]:[row]};
        }
        if (command==='cancel_external_scan') { calls.push({command,...args}); return; }
        if (command==='preview_external_chat') {
          calls.push({command,...args});
          if (fixture.slow) await new Promise(resolve => Object.assign(fixture,{finishPreview:resolve}));
          if (fixture.fail) throw '来源记录已变化或不可用，请重新加载。';
          return {row:{key:'synthetic',revision:'one',title:'fixture',count:2,resume:true},messages:[{role:'user',text:'one'},{role:'assistant',text:'two'}]};
        }
        if (command==='change_conversation') {
          calls.push(args);
          const {target,conversationId}=args;
          const state=states.find(s=>s.chatArea===target.chatArea)!;
          if (state.generation!==target.generation || state.conversationId!==target.queueId || target.projectId!==projectId) throw 'stale';
          if (fixture.pause) throw '当前工作区还有未结束的任务，请先处理队列。';
          if (fixture.undelivered) throw '此会话还有结果未送达手机，暂不能切换。';
          const prior=rows.find(r=>r.owner===target.chatArea)!;
          const next=conversationId===null ? {id:crypto.randomUUID(),summary:'',lastModified:Date.now(),owner:null} : rows.find(r=>r.id===conversationId)!;
          if (fixture.fail || next.owner) throw '会话已被占用，请选择其他会话。';
          if (!conversationId) {
            if (args.source && fixture.large) next.summary = 'restored';
            rows.push(next);
          }
          prior.owner=null; next.owner=target.chatArea; state.conversationId=next.id;state.generation+=2;
          return structuredClone(state);
        }
        throw 'unexpected';
      },
    }});
  }, {language,undelivered});
  await page.setViewportSize({width:1040,height:890}); await page.emulateMedia({colorScheme:'dark'});await page.goto('/');
  await page.locator('[data-area=main]').click();
  const chat=page.frameLocator('iframe'), input=chat.locator('[data-role=composer]');
  await expect(chat.locator('[data-cli-input]')).toBeVisible();
  const list=page.getByRole('button',{name:'切换会话'}), create=page.getByRole('button',{name:'新建会话'});
  const drawer=page.locator('.conversation-drawer');
  const row=(name:string)=>drawer.locator('.conversation-item').filter({hasText:name});
  const calls=()=>page.evaluate(()=>Reflect.get(window,'sessionsFixture').calls);
  return {chat,input,list,create,drawer,row,calls,errors};
}

test('Claude Code: opt-in preview, parent scope, cancellation and isolated restore',async({page},info)=>{
  const {list,drawer,calls,errors}=await setup(page);
  await list.click(); expect(await calls()).toHaveLength(0);
  const restore=drawer.locator('.restore-entry'); await restore.hover(); await restore.press('Enter');
  await drawer.getByRole('button',{name:'上级工作区'}).click(); await expect(drawer).toContainText('暂无会话');
  await drawer.getByRole('button',{name:'当前项目'}).click();
  await page.evaluate(()=>{ Reflect.get(window,'sessionsFixture').fail=true; });
  await drawer.locator('.restore-source').click(); await expect(drawer.getByRole('alert')).toContainText('来源记录已变化');
  await page.evaluate(()=>{ Reflect.get(window,'sessionsFixture').fail=false; });
  await drawer.getByRole('button',{name:'重新加载'}).click();
  await drawer.locator('.restore-source').click(); await expect(drawer).toContainText('two');
  await page.keyboard.press('Escape'); await expect(drawer).toHaveCount(0);
  expect((await calls()).every((x:any)=>x.command)).toBe(true);
  await list.click(); await restore.click(); await drawer.locator('.restore-source').click();
  await drawer.getByRole('checkbox').uncheck(); await expect(drawer).toContainText('仅历史');
  await drawer.getByRole('button',{name:'并行任务区'}).click();
  await drawer.screenshot({path:info.outputPath('restore.png')});
  await drawer.getByRole('button',{name:'确认恢复'}).click(); await expect(drawer).toHaveCount(0);
  expect((await calls()).at(-1)).toMatchObject({target:{chatArea:'parallel'},source:{key:'synthetic',revision:'one',parent:false},resume:false});
  expect(errors).toEqual([]);
});

test('Claude Code: progressive scan, early preview, reason counts and stale scope',async({page},info)=>{
  const {list,drawer,errors,calls}=await setup(page);
  await page.evaluate(()=>{Reflect.get(window,'sessionsFixture').slow=true;});
  await list.click(); await drawer.locator('.restore-entry').click();
  const row=drawer.locator('.restore-source').first();
  await expect(drawer.getByRole('status')).toContainText('1 / 3');
  await expect(drawer.locator('progress')).toHaveAttribute('value','1.35');
  await row.hover(); await expect(row).toBeEnabled();
  await drawer.screenshot({path:info.outputPath('loading.png')});
  await row.press('Enter'); await expect(row).toContainText('正在加载预览');
  await page.evaluate(()=>Reflect.get(window,'sessionsFixture').finishPreview());
  await expect(drawer.locator('.restore-preview')).toContainText('不导入工具调用、结果或授权');
  await page.evaluate(()=>Reflect.get(window,'sessionsFixture').finishScan());
  await expect(drawer.locator('.restore-preview')).toContainText('two');
  await drawer.getByRole('button',{name:'返回'}).click();
  await expect(drawer.locator('.restore-skipped')).toHaveCount(4);
  await expect(drawer.locator('.restore-source')).toHaveCount(2);
  await drawer.getByRole('button',{name:'重新加载'}).click();
  await expect(drawer.getByRole('status')).toContainText('1 / 3');
  await row.click(); await expect(row).toContainText('正在加载预览');
  await drawer.getByRole('button',{name:'上级工作区'}).click(); await expect(drawer).toContainText('暂无会话');
  await page.evaluate(()=>{const f=Reflect.get(window,'sessionsFixture');f.finishScan();f.finishPreview();});
  await expect(drawer.locator('.restore-source,.restore-preview,progress')).toHaveCount(0);
  expect((await calls()).some((c:any)=>c.command==='cancel_external_scan')).toBe(true);
  await drawer.getByRole('button',{name:'当前项目'}).click(); await expect(row).toBeEnabled();
  await page.keyboard.press('Escape'); await expect(drawer).toHaveCount(0);
  await page.evaluate(()=>Reflect.get(window,'sessionsFixture').finishScan());
  expect(errors).toEqual([]);
});

test('Claude Code: large restored history pages and full search preserve live rows and draft',async({page},info)=>{
  const {list,drawer,chat,input,errors}=await setup(page);
  await page.evaluate(()=>{Reflect.get(window,'sessionsFixture').large=true;});
  await list.click(); await drawer.locator('.restore-entry').click();
  await drawer.locator('.restore-source').click(); await drawer.getByRole('button',{name:'确认恢复'}).click();
  const rendered=chat.locator('[data-restored-page][data-id]'), live=chat.locator('[data-id="live"]');
  await expect(rendered).toHaveCount(80); await expect(rendered.last()).toContainText('question-7651!');
  await input.fill('draft'); await live.evaluate(el=>el.setAttribute('data-original','yes'));
  const earlier=chat.getByRole('button',{name:'加载更早消息'});
  await earlier.hover(); await earlier.press('Enter'); await expect(rendered.first()).toContainText('question-7492!');
  await page.locator('.history-actions > button').click();
  await page.getByRole('button',{name:'搜索记录'}).click();
  const search=page.locator('.history-search input');
  await search.fill('question-1!');
  await expect(chat.locator('[data-history-match]')).toContainText('question-1!');
  await expect(rendered).toHaveCount(52); await search.press('Escape');
  await page.setViewportSize({width:320,height:720});
  const newer=chat.getByRole('button',{name:'较新消息'});
  await newer.hover(); await page.screenshot({path:info.outputPath('older.png')});
  await newer.click(); await expect(rendered.first()).toContainText('question-52!');
  await chat.getByRole('button',{name:'返回最新消息'}).click();
  await expect(rendered.last()).toContainText('question-7651!');
  await expect(live).toHaveAttribute('data-original','yes'); await expect(input).toHaveValue('draft');
  expect(errors).toEqual([]);
});

for (const code of Object.keys(languages) as Language[]) test(`Claude Code: ${code} 320px`, async({page},info)=>{
  const {drawer}=await setup(page,code);
  await page.getByRole('button',{name:translator(code)('切换会话'),exact:true}).click();
  await page.evaluate(()=>{Reflect.get(window,'sessionsFixture').slow=true;});
  await drawer.locator('.restore-entry').click(); await page.setViewportSize({width:320,height:710});
  await page.emulateMedia({colorScheme:code==='de'?'light':'dark'});
  const row=drawer.locator('.restore-source').first();
  await expect(drawer.locator('progress')).toBeVisible(); await row.focus();
  expect(await drawer.locator('.restore-chats').evaluate(el=>el.scrollWidth-el.clientWidth)).toBeLessThanOrEqual(1);
  if(code==='de')await drawer.screenshot({path:info.outputPath('loading-narrow.png')});
  await page.evaluate(()=>{const f=Reflect.get(window,'sessionsFixture');f.slow=false;f.finishScan();});
  await expect(drawer.locator('.restore-skipped')).toHaveCount(4);
  expect(await drawer.locator('.restore-chats').evaluate(el=>el.scrollWidth-el.clientWidth)).toBeLessThanOrEqual(1);
  await row.press('Enter'); await expect(drawer.locator('.restore-preview')).toBeVisible();
  expect(await drawer.locator('.restore-chats').evaluate(el=>el.scrollWidth-el.clientWidth)).toBeLessThanOrEqual(1);
  if(code==='de')await drawer.screenshot({path:info.outputPath('restore-narrow.png')});
});

test('Conversation title: edit, cancel, move and reset without replacing the composer or transcript', async ({page},info)=>{
  const {chat,input,list,create,row,calls,errors}=await setup(page);
  const original='核对图片生成与工具调用', next='整理跨区会话的验收记录';
  const main=page.locator('[data-area=main]'), parallel=page.locator('[data-area=parallel]');
  const heading=page.locator('.destination strong'), edit=page.getByRole('button',{name:'编辑标题'});
  const dialog=page.getByRole('dialog',{name:'修改会话标题'}), field=dialog.getByRole('textbox',{name:'会话标题'});
  await expect(main.locator('.truncate')).toHaveText(original);
  await expect(parallel.locator('.truncate')).toHaveText('检查并行任务');
  await expect(main.getByRole('img')).toHaveAccessibleName('主工作区');
  await expect(parallel.getByRole('img')).toHaveAccessibleName('并行任务区');
  expect(await main.locator('path').getAttribute('d')).not.toBe(await parallel.locator('path').getAttribute('d'));
  await expect(heading).toHaveText(original);
  expect(await page.evaluate(()=>Reflect.get(window,'sessionsFixture').reads)).toBe(1);
  await input.fill('保留草稿');await input.evaluate(el=>el.setAttribute('data-original','yes'));
  await edit.hover();await page.locator('.topbar').screenshot({path:info.outputPath('heading.png')});
  await page.locator('.project-tree section').screenshot({path:info.outputPath('rows.png')});
  await edit.press('Enter');await expect(field).toBeFocused();await expect(field).toHaveValue(original);
  expect(await field.evaluate((e:HTMLInputElement)=>[e.selectionStart,e.selectionEnd,e.maxLength])).toEqual([0,original.length,120]);
  await field.fill(next);await field.press('Escape');await expect(dialog).toHaveCount(0);await expect(edit).toBeFocused();
  expect(await calls()).toHaveLength(0);await expect(heading).toHaveText(original);
  await heading.click();await field.fill('  '+next+'  ');await field.press('Enter');
  await expect(heading).toHaveText(next);await expect(main.locator('.truncate')).toHaveText(next);
  await expect(parallel.locator('.truncate')).toHaveText('检查并行任务');
  await expect(input).toHaveValue('保留草稿');await expect(input).toHaveAttribute('data-original','yes');
  await expect(chat.locator('[data-role=messages]')).toContainText(original);
  expect(await calls()).toEqual([{title:next,target:{projectId:expect.any(String),queueId:expect.any(String),chatArea:'main',generation:1}}]);
  await create.click();await expect(heading).toHaveText('新会话');await expect(main.locator('.truncate')).toHaveText('新会话');
  await parallel.click();await expect(heading).toHaveText('检查并行任务');await list.click();await row(next).click();
  await expect(heading).toHaveText(next);await expect(parallel.locator('.truncate')).toHaveText(next);
  await expect(page.locator('.conversation-heading .area-symbol')).toHaveAccessibleName('并行任务区');
  await expect(input).toHaveValue('保留草稿');await expect(chat.locator('[data-role=messages]')).toContainText(original);
  await edit.locator('svg').click();await field.fill('   ');await dialog.getByRole('button',{name:'保存'}).click();
  await expect(heading).toHaveText(original);await expect(parallel.locator('.truncate')).toHaveText(original);
  const all=await calls();expect(all).toHaveLength(4);
  expect(all[3]).toEqual({title:'',target:{...all[0].target,chatArea:'parallel',generation:4}});
  expect(errors).toEqual([]);
});

test('Conversation title: only a saved first prompt updates an untitled area', async ({page})=>{
  const {create,input,errors}=await setup(page);
  const heading=page.locator('.destination strong');
  await create.click();await expect(heading).toHaveText('新会话');
  await input.fill('只是草稿');await expect(heading).toHaveText('新会话');
  await page.evaluate(()=>{
    const f=Reflect.get(window,'sessionsFixture');
    f.rows.find((row:{owner:string})=>row.owner==='main').summary='第一条已保存的消息';
    f.states[0].queueVersion++;
  });
  await expect(heading).toHaveText('第一条已保存的消息');
  await expect(page.locator('[data-area=main] .truncate')).toHaveText('第一条已保存的消息');
  await expect(input).toHaveValue('只是草稿');
  expect(await page.evaluate(()=>Reflect.get(window,'sessionsFixture').reads)).toBe(3);
  expect(errors).toEqual([]);
});

test('Conversation title: reject stale edits and keep a failed save local', async ({page})=>{
  const {calls,errors}=await setup(page);
  const heading=page.locator('.destination strong'), dialog=page.locator('.title-dialog'), field=dialog.locator('input');
  await expect(heading).toHaveText('核对图片生成与工具调用');
  await heading.click();await field.fill('标题 ');await field.press('Enter');
  await expect(dialog.getByRole('alert')).toHaveText('名称无效。请输入不超过 120 个字符的单行名称。');
  expect(await calls()).toHaveLength(0);await field.fill('暂不落盘');
  await page.evaluate(()=>{Reflect.get(window,'sessionsFixture').failTitle=true;});
  await field.press('Enter');await expect(dialog.getByRole('alert')).toHaveText('无法保存会话标题。请核对当前会话后重试。');
  await expect(field).toHaveValue('暂不落盘');await expect(heading).toHaveText('核对图片生成与工具调用');
  await page.evaluate(()=>{Reflect.get(window,'sessionsFixture').states[0].generation++;});
  await expect(dialog).toHaveCount(0);await expect(heading).toHaveText('核对图片生成与工具调用');
  expect(await calls()).toHaveLength(1);expect(errors).toEqual([]);
});

for (const code of Object.keys(languages) as Language[]) {
  test(`Conversation title: ${code} long titles preserve icons, status and controls`, async ({page},info)=>{
    const {errors}=await setup(page,code);
    const t=translator(code), text='核对工作区与并行任务'.repeat(12);
    const edit=page.getByRole('button',{name:t('编辑标题'),exact:true}), dialog=page.locator('.title-dialog');
    await edit.click();await dialog.locator('input').fill(text);await dialog.locator('input').press('Enter');
    const title=page.locator('.destination strong'), main=page.locator('[data-area=main]');
    await expect(title).toHaveText(text);await expect(title).toHaveAttribute('title',text);
    for (const width of [760,320]) for (const theme of ['light','dark'] as const) {
      await page.setViewportSize({width,height:720});await page.emulateMedia({colorScheme:theme});
      await expect(page.locator('html')).toHaveAttribute('data-theme',theme);
      const capture=code==='zh-cn'||code==='de';
      const shot=(name:string)=>info.outputPath(`${code}-${width}-${theme}-${name}.png`);
      await edit.hover();await expect(edit.locator('svg')).toBeInViewport({ratio:1});
      await expect(page.locator('.conversation-heading .area-symbol')).toHaveAccessibleName(t('主工作区'));
      await expect(page.locator('.toolbar')).toBeInViewport({ratio:1});
      expect(await title.evaluate(el=>el.clientWidth>=24 && el.clientWidth<el.scrollWidth && getComputedStyle(el).textOverflow==='ellipsis')).toBe(true);
      expect(await page.locator('.topbar').evaluate(el=>el.scrollWidth-el.clientWidth)).toBeLessThanOrEqual(1);
      expect(await page.locator('.destination > .truncate').evaluate(el=>el.scrollWidth-el.clientWidth)).toBeLessThanOrEqual(1);
      if(capture)await page.locator('.topbar').screenshot({path:shot('bar')});
      await edit.click();await expect(dialog).toHaveAccessibleName(t('修改会话标题'));
      await expect(dialog.locator('input')).toHaveValue(text);await expect(dialog).toBeInViewport({ratio:1});
      expect(await dialog.evaluate(el=>el.scrollWidth-el.clientWidth)).toBeLessThanOrEqual(1);
      if(capture)await dialog.screenshot({path:shot('edit')});
      await dialog.getByRole('button',{name:t('取消')}).click();
      if(width===320)await page.getByRole('button',{name:t('展开左栏')}).click();
      await main.hover();await expect(main.locator('.truncate')).toHaveAttribute('title',text);
      await expect(main.locator('.small-status')).toBeInViewport({ratio:1});
      expect(await main.evaluate(el=>el.scrollWidth<=el.clientWidth+1 && el.querySelector('.truncate')!.getBoundingClientRect().right<el.querySelector('.small-status')!.getBoundingClientRect().left)).toBe(true);
      if(capture)await page.locator('.project-tree section').screenshot({path:shot('rows')});
      if(width===320)await page.keyboard.press('Escape');
    }
    expect(errors).toEqual([]);
  });
}

test('Conversations: open, create, switch across areas, preserve drafts and exclusive owners', async ({page},info)=>{
  const {chat,input,list,create,drawer,row,calls,errors}=await setup(page);
  const old='核对图片生成与工具调用';
  await expect(page.locator('.topbar .icon-button')).toHaveCount(2);
  await expect(page.locator('.topbar [aria-label=预览], .topbar [aria-label=收起右栏]')).toHaveCount(0);
  await input.fill('第一份未发送草稿');await list.hover();
  if(info.project.name==='chromium')await page.screenshot({path:info.outputPath('buttons.png')});
  await list.click();await expect(row(old)).toHaveAttribute('aria-current','true');await expect(row(old)).toBeDisabled();
  await expect(row('检查并行任务')).toBeDisabled(); await expect(row('检查并行任务')).toContainText('并行任务区');
  await expect(drawer.locator('h3')).toContainText(['今天','昨天','本周','本月']);
  await row('调整工作区').hover(); await expect(row('调整工作区')).toHaveAttribute('title',/调整工作区.*调整工作区/);
  if(info.project.name==='chromium')await page.screenshot({path:info.outputPath('desktop.png')});
  await page.keyboard.press('Escape');await expect(drawer).toHaveCount(0);await expect(list).toBeFocused();
  expect(await calls()).toHaveLength(0); await create.hover(); await create.click();
  await expect(chat.locator('[data-role=messages]')).toContainText('暂无历史记录'); await expect(input).toHaveValue('');
  await input.fill('新的草稿');await page.locator('[data-area=parallel]').click();await expect(chat.locator('[data-role=messages]')).toContainText('检查并行任务');
  await list.click();await expect(row(old)).toBeEnabled();await expect(row('新会话')).toBeDisabled();await row(old).click();
  await expect(drawer).toHaveCount(0);await expect(input).toHaveValue('第一份未发送草稿');
  await expect(chat.locator('.assistantUsageFooter_07S1Yg')).toContainText('75%');
  await page.locator('[data-area=main]').click();await expect(input).toHaveValue('新的草稿');await list.click();
  await expect(row(old)).toBeDisabled();await expect(row(old)).toContainText('并行任务区');
  await expect(row('检查并行任务')).toBeEnabled();expect(await calls()).toHaveLength(2);
  await page.setViewportSize({width:320,height:680});await page.emulateMedia({colorScheme:'light'});
  await row('调整工作区').hover();await expect(drawer).toBeInViewport({ratio:1});
  expect(await drawer.evaluate(d=>d.scrollWidth-d.clientWidth)).toBeLessThanOrEqual(1);
  if(info.project.name==='chromium')await page.screenshot({path:info.outputPath('narrow.png')});
  await row('调整工作区').click();await expect(chat.locator('[data-role=messages]')).toContainText('调整工作区');
  await expect(input).toHaveValue(''); expect(errors).toEqual([]);
});

test('Z34 conversation drawer: Escape, long title selection and the saved composer name', async ({page})=>{
  const {chat,input,list,drawer,row,calls,errors}=await setup(page);
  await list.press('Enter'); await expect(drawer).toBeVisible();
  await page.keyboard.press('Escape'); await expect(list).toBeFocused();
  await list.press('Space'); await row('调整工作区').press('Enter');
  await expect(drawer).toHaveCount(0);
  await expect(chat.locator('[data-role=messages]')).toContainText('调整工作区');
  await expect(input).toBeEditable();
  await expect.soft(input).toHaveAccessibleName(/.+/, {timeout:1000});
  await expect.soft(list).toBeFocused({timeout:1000});
  expect(await calls()).toHaveLength(1);expect(errors).toEqual([]);
});

test('Chat menu: create a conversation and open the shared list', async ({page},info)=>{
  const {chat,input,drawer,row,calls,errors}=await setup(page);
  const old='核对图片生成与工具调用', trigger=page.locator('.history-actions > button'), menu=page.locator('.history-menu');
  const item=(name:string)=>menu.getByRole('button',{name,exact:true});
  await input.fill('主区草稿');await trigger.click();
  await expect(menu.getByRole('button').filter({hasNotText:'项目工具'})).toHaveText(['搜索记录','导出 Markdown','创建新会话','会话列表']);
  await item('会话列表').hover();
  if(info.project.name==='chromium')await page.screenshot({path:info.outputPath('menu.png')});
  await item('会话列表').press('Enter');await expect(menu).toHaveCount(0);
  await expect(drawer.locator('h3')).toContainText(['今天','昨天','本周','本月']);
  await expect(row(old)).toHaveAttribute('aria-current','true');
  if(info.project.name==='chromium')await page.screenshot({path:info.outputPath('list.png')});
  await page.keyboard.press('Escape');await expect(drawer).toHaveCount(0);await expect(trigger).toBeFocused();
  expect(await calls()).toHaveLength(0);await expect(input).toHaveValue('主区草稿');
  await trigger.click();await item('创建新会话').click();
  await expect(chat.locator('[data-role=messages]')).toContainText('暂无历史记录');await expect(input).toHaveValue('');
  expect(await calls()).toEqual([{conversationId:null,target:expect.objectContaining({chatArea:'main',generation:1})}]);
  await trigger.click();await item('会话列表').click();await row(old).click();
  await expect(drawer).toHaveCount(0);await expect(input).toHaveValue('主区草稿');
  await expect(chat.locator('[data-role=messages]')).toContainText(old);
  await expect(page.getByRole('button',{name:'切换会话'})).toBeFocused();
  await page.evaluate(()=>{const s=Reflect.get(window,'sessionsFixture').states[0];s.status='running';});
  await expect(page.getByRole('button',{name:'新建会话'})).toBeDisabled();
  await trigger.click();await expect(item('创建新会话')).toBeDisabled();await expect(item('会话列表')).toBeEnabled();
  expect(await calls()).toHaveLength(2);expect(errors).toEqual([]);
});

for (const code of Object.keys(languages) as Language[]) test(`Chat menu: ${code} conversation entries fit`, async ({page},info)=>{
  const {errors}=await setup(page,code);const t=translator(code), menu=page.locator('.history-menu');
  for (const width of [760,320]) for (const theme of ['light','dark'] as const) {
    await page.setViewportSize({width,height:720});await page.emulateMedia({colorScheme:theme});
    await expect(page.locator('html')).toHaveAttribute('data-theme',theme);
    await page.locator('.history-actions > button').click();
    const style=(el:Element)=>{const c=getComputedStyle(el);return [c.fontSize,c.lineHeight,c.padding,c.gap,c.color,el.getBoundingClientRect().left];};
    const peer=await menu.getByRole('button',{name:t('导出 Markdown'),exact:true}).evaluate(style);
    for (const name of ['创建新会话','会话列表'] as const) {
      const entry=menu.getByRole('button',{name:t(name),exact:true});
      await expect(entry).toBeInViewport({ratio:1});expect(await entry.evaluate(style)).toEqual(peer);
    }
    if(info.project.name==='chromium'&&(code==='zh-cn'||code==='de'))await menu.screenshot({path:info.outputPath(`${width}-${theme}.png`)});
    await page.keyboard.press('Escape');
  }
  expect(errors).toEqual([]);
});

test('Conversations: stale owner and unfinished queue cannot clear a draft', async ({page})=>{
  const {input,list,create,drawer,row,calls,errors}=await setup(page);
  await input.fill('不能丢失');await list.click();await page.evaluate(()=>{Reflect.get(window,'sessionsFixture').fail=true;});
  await row('整理项目文档').click();await expect(drawer.getByRole('alert')).toContainText('占用');
  await page.keyboard.press('Escape');await expect(drawer).toHaveCount(0);await expect(input).toHaveValue('不能丢失');
  await page.evaluate(()=>{Reflect.get(window,'sessionsFixture').pause=true;});await create.click();
  await expect(page.getByRole('alert')).toContainText('队列');await expect(input).toHaveValue('不能丢失');
  expect(await calls()).toHaveLength(2);expect(errors).toEqual([]);
});

test('Conversations: a switch that waits for the phone leads to the reason and stays until it is read', async ({page},info)=>{
  await page.clock.install();
  const {input,list,create,drawer,row,calls,errors}=await setup(page,'zh-cn',true);
  const notice=page.locator('.conversation-error'), panel=page.locator('.remote-office'), why=page.getByRole('button',{name:'查看原因'});
  /** The panel shows the folder of this conversation, and closing it returns to the control that was refused. */
  async function explained() {
    await expect(panel).toHaveAttribute('data-view','project');await expect(panel.locator('.office-title')).toHaveText('test-code');
    await expect(panel.locator('.office-results')).toContainText('登录发起任务的账号后才能发送');await expect(notice).toHaveCount(0);
    await page.keyboard.press('Escape');await expect(page.locator('dialog')).toHaveCount(0);await expect(list).toBeFocused();
  }
  await input.fill('不能丢失');await create.click();await expect(notice).toContainText('此会话还有结果未送达手机，暂不能切换。');
  await page.clock.fastForward(20000);await expect(why).toBeVisible();await expect(notice).toHaveAttribute('role','alert');
  await page.screenshot({path:info.outputPath('refused.png')});await why.click();await explained();
  // The list keeps the refusal next to the conversations. Its way out closes the drawer first.
  await list.click();await row('整理项目文档').click();await expect(drawer.getByRole('alert')).toContainText('未送达手机');
  await page.screenshot({path:info.outputPath('list.png')});await why.click();await expect(drawer).toHaveCount(0);await explained();
  await create.click();await notice.getByRole('button',{name:'关闭'}).click();await expect(notice).toHaveCount(0);await expect(list).toBeFocused();
  // A refusal that the queue settles still leaves by itself, and offers nothing about a phone.
  await page.evaluate(()=>{Reflect.get(window,'sessionsFixture').pause=true;});await create.click();await expect(notice).toContainText('请先处理队列');
  await expect(why).toHaveCount(0);await page.clock.fastForward(20000);await expect(notice).toHaveCount(0);
  await expect(input).toHaveValue('不能丢失');expect(await calls()).toHaveLength(4);expect(errors).toEqual([]);
});

for (const code of Object.keys(languages) as Language[]) test(`Conversations: ${code} reason for a refused switch fits`, async ({page},info)=>{
  const {errors}=await setup(page,code,true);const t=translator(code), notice=page.locator('.conversation-error'), why=page.getByRole('button',{name:t('查看原因')});
  for (const width of [760,320]) for (const theme of ['light','dark'] as const) {
    await page.setViewportSize({width,height:640});await page.emulateMedia({colorScheme:theme});await expect(page.locator('html')).toHaveAttribute('data-theme',theme);
    await page.getByRole('button',{name:t('新建会话')}).click();await expect(notice).toContainText(t('此会话还有结果未送达手机，暂不能切换。'));
    for (const part of [notice,why,notice.getByRole('button',{name:t('关闭')})]) await expect(part).toBeInViewport({ratio:1});
    expect(await notice.evaluate(el=>el.scrollWidth<=el.clientWidth)).toBe(true);
    if(info.project.name==='webkit')await notice.screenshot({path:info.outputPath(`${width}-${theme}.png`)});
    await notice.getByRole('button',{name:t('关闭')}).click();
  }
  await page.getByRole('button',{name:t('切换会话')}).click();await page.locator('.conversation-item:enabled').first().click();
  await expect(why).toBeInViewport({ratio:1});await page.screenshot({path:info.outputPath('drawer.png')});expect(errors).toEqual([]);
});
