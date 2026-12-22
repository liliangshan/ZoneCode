import { expect, test, type Page } from '@playwright/test';
import { languages, translator, type Language } from '../../src/i18n/index.ts';

async function setup(page: Page, language: Language = 'zh-cn') {
  const errors: string[] = [];
  page.on('pageerror', e => errors.push(e.message));
  await page.addInitScript((language) => {
    if (window !== top) return;
    const projectId = crypto.randomUUID(), long = '调整工作区工具栏的交互和布局'.repeat(12);
    const rows = ['核对图片生成与工具调用', '检查并行任务', long, '整理项目文档', '修复手机端导航', '添加模型选择'].map((summary,i) => ({
      id: crypto.randomUUID(), summary, lastModified: Date.now() - [0,0,1,4,14,65][i]! * 86400000, owner: ['main','parallel'][i] ?? null,
    }));
    const states = ['main','parallel'].map((chatArea,i) => ({ projectId,chatArea,conversationId:rows[i]!.id, generation: i+1, status:'idle',
      pid:100+i,cwd:'/fixture/test-code',queueVersion:1,contextLimit:1000000,compactAt:784000,executionReady:true }));
    const calls: any[] = [];
    const messages = new Map(rows.map(r => [r.id, r.summary]));
    const fixture = {calls, states, rows, fail: false, pause: false, failTitle: false, reads: 0};
    Object.assign(window,{ isTauri:true, sessionsFixture:fixture, __TAURI_INTERNALS__: {
      transformCallback:()=>1,unregisterCallback:()=>{},
      async invoke(command:string,args:any) {
        if (command==='list_projects') return {conversationTitles:true,projects:[{projectId,displayName:'test-code',path:'/fixture/test-code',state:'open',runtimes:structuredClone(states)}],setup:{finished:true}};
        if (command==='runtime_states') return structuredClone(states);
        if (command==='load_preferences') return {language};
        if (command==='list_providers') return [];
        if (command==='load_area') {
          const item=rows.find(r=>r.owner===args.chatArea)!;
          return {...args,state:'open',queue:{queueId:item.id,version:1,paused:null,items:[]},draft:{text:'',attachments:[]},
            messages:messages.has(item.id) ? [{id:'u',role:'user',createdAt:item.lastModified,segments:[{id:'body',kind:'text',text:messages.get(item.id)}]},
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
        if (command==='change_conversation') {
          calls.push(args);
          const {target,conversationId}=args;
          const state=states.find(s=>s.chatArea===target.chatArea)!;
          if (state.generation!==target.generation || state.conversationId!==target.queueId || target.projectId!==projectId) throw 'stale';
          if (fixture.pause) throw '当前工作区还有未结束的任务，请先处理队列。';
          const prior=rows.find(r=>r.owner===target.chatArea)!;
          const next=conversationId===null ? {id:crypto.randomUUID(),summary:'',lastModified:Date.now(),owner:null} : rows.find(r=>r.id===conversationId)!;
          if (fixture.fail || next.owner) throw '会话已被占用，请选择其他会话。';
          if (!conversationId) rows.push(next);
          prior.owner=null; next.owner=target.chatArea; state.conversationId=next.id;state.generation+=2;
          return structuredClone(state);
        }
        throw 'unexpected';
      },
    }});
  }, language);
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

test('Conversations: stale owner and unfinished queue cannot clear a draft', async ({page})=>{
  const {input,list,create,drawer,row,calls,errors}=await setup(page);
  await input.fill('不能丢失');await list.click();await page.evaluate(()=>{Reflect.get(window,'sessionsFixture').fail=true;});
  await row('整理项目文档').click();await expect(drawer.getByRole('alert')).toContainText('占用');
  await page.keyboard.press('Escape');await expect(drawer).toHaveCount(0);await expect(input).toHaveValue('不能丢失');
  await page.evaluate(()=>{Reflect.get(window,'sessionsFixture').pause=true;});await create.click();
  await expect(page.getByRole('alert')).toContainText('队列');await expect(input).toHaveValue('不能丢失');
  expect(await calls()).toHaveLength(2);expect(errors).toEqual([]);
});
