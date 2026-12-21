import { expect, test, type Page } from '@playwright/test';

async function setup(page: Page) {
  const errors: string[] = [];
  page.on('pageerror', e => errors.push(e.message));
  await page.addInitScript(() => {
    if (window !== top) return;
    const projectId = crypto.randomUUID(), long = '调整工作区工具栏的交互和布局'.repeat(12);
    const rows = ['核对图片生成与工具调用', '检查并行任务', long, '整理项目文档', '修复手机端导航', '添加模型选择'].map((summary,i) => ({
      id: crypto.randomUUID(), summary, lastModified: Date.now() - [0,0,1,4,14,65][i]! * 86400000, owner: ['main','parallel'][i] ?? null,
    }));
    const states = ['main','parallel'].map((chatArea,i) => ({ projectId,chatArea,conversationId:rows[i]!.id, generation: i+1, status:'idle',
      pid:100+i,cwd:'/fixture/test-code',queueVersion:1,contextLimit:1000000,compactAt:784000,executionReady:true }));
    const calls: any[] = [];
    const fixture = {calls, fail: false, pause: false};
    Object.assign(window,{ isTauri:true, sessionsFixture:fixture, __TAURI_INTERNALS__: {
      transformCallback:()=>1,unregisterCallback:()=>{},
      async invoke(command:string,args:any) {
        if (command==='list_projects') return {projects:[{projectId,displayName:'test-code',path:'/fixture/test-code',state:'open',runtimes:structuredClone(states)}],setup:{finished:true}};
        if (command==='runtime_states') return structuredClone(states);
        if (command==='load_preferences') return null;
        if (command==='list_providers') return [];
        if (command==='load_area') {
          const item=rows.find(r=>r.owner===args.chatArea)!;
          return {...args,state:'open',queue:{queueId:item.id,version:1,paused:null,items:[]},draft:{text:'',attachments:[]},
            messages:item.summary ? [{id:'u',role:'user',createdAt:item.lastModified,segments:[{id:'body',kind:'text',text:item.summary}]},
              {id:'r',role:'assistant',createdAt:item.lastModified,segments:[{id:'body',kind:'text',text:'已核对。'}],usage:{input:10,output:8,cached:30,cacheWrite:0}}]:[],
            selection:{normal:null,taskFlow:null,compaction:null},policy:{reasoningEffort:'auto',permissionMode:'acceptEdits',autoCompact:false}};
        }
        if (command==='list_conversations' && args.projectId===projectId) return structuredClone(rows);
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
  });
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
