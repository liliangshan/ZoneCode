import { expect, test, type Page } from '@playwright/test';
import { riverPng } from './riverPng';

/** Exercise the actual desktop shell and iframe with isolated IPC and local-only, synthetic dictation. */
async function open(page: Page, voice = false, legacy = false) {
  const errors: string[] = [];
  page.on('pageerror', e => errors.push(e.message));
  await page.addInitScript(({voice, legacy}) => {
    if (window !== top) return;
    const projectId = crypto.randomUUID(), providerId = crypto.randomUUID(), revision = crypto.randomUUID();
    const calls: any[] = [], items: any[] = [];
    const agents: Record<string, boolean> = {};
    let version = 1, paused: string | null = null, release: () => void = () => {};
    let events: { onmessage: (value: unknown) => void };
    const pictures: any[] = [], messages: any[] = [];
    let deliver: () => void = () => {};
    let imageView = { revision: crypto.randomUUID(), needsKey:legacy, hasApiKey: false, customModel: legacy ? 'old-image' : '', config: {
      source:'provider', providerId, modelId:'local', enabled:true, authMode:'bearer',baseUrl:legacy ? 'https://images.invalid/v1' : '',
      supportsPng:true,supportsJpg:false,supportsGif:false,supportsSvg:false,
    } };
    const queues = { main: crypto.randomUUID(), parallel: crypto.randomUUID() };
    const states = ['main', 'parallel'].map((chatArea, index) => ({ projectId, chatArea, generation: index + 1, pid: 140 + index,
      cwd: '/demo/site', status: 'idle', executionReady: true, queueVersion: 1, contextTokens: index ? undefined : 752800, contextLimit: 1000000, compactAt: 784000 }));
    /** A single final result, never a live OS microphone or network request. */
    class Speech {
      local = false;
      onresult!: (event: unknown) => void;
      onend!: () => void;
      /** Require the application to opt into local processing. */
      get processLocally() { return this.local; }
      /** Mirror the supported Web Speech property on the prototype. */
      set processLocally(v: boolean) { this.local = v; }
      /** Deliver only after the explicit listening action. */
      start() {
        if (!this.local) throw new Error('remote speech is forbidden');
        this.onresult({ results: [{ isFinal: true, 0: { transcript: '河畔散步' } }] });
        this.onend();
      }
      /** The fixture has no residual hardware to close. */
      abort() {}
    }
    Object.defineProperty(window, 'SpeechRecognition', { value: voice ? Speech : undefined, configurable: true });
    function flowSnapshot(reason: 'retry' | 'exhausted' | 'hold' | 'review', retriesUsed: number) {
      const row = items[0];
      row.state = reason === 'review' ? 'unknown' : 'waiting';
      if (reason !== 'review') delete row.executionId;
      row.revision++;
      if(reason==='hold' && Reflect.get(window,'shortcutTest').lostTicket) row.failureReason='autoContinue';
      else delete row.failureReason;
      row.flowStatus = {stepId:'check-1', reason, retriesUsed, requiresReview:reason==='review',
        ...(reason==='retry'?{remainingMs:4000}:{})};
      paused = reason==='exhausted'?'noProgress':reason==='hold'?'manual':reason==='review'?'unknown':null;
      states[0]!.queueVersion=++version;
    }
    Object.assign(window, { isTauri: true, shortcutTest: { calls, flowSnapshot, release: () => release(), deliver: () => deliver() }, __TAURI_INTERNALS__: {
      transformCallback: () => 1, unregisterCallback: () => {},
      /** Keep results scoped, with a delayed image response that outlives document navigation. */
      async invoke(command: string, args: any) {
        if (command === 'list_projects') return { systemEvents: true, setup: { finished: true }, projects: [{ projectId, path: '/demo/site', displayName: '河畔网站', state: 'open', runtimes: structuredClone(states) }] };
        if (command === 'watch_system') { events = args.events; return; }
        if (command === 'image_config') return structuredClone(imageView);
        if (command === 'image_tasks') return structuredClone(pictures.filter(task => task.scope.queueId === args.scope.queueId));
        if (command === 'image_open') {
          const task = pictures.find(t => t.taskId === args.taskId && t.scope.queueId === args.scope.queueId);
          const file = task?.images.find((f: {id: string}) => f.id === args.imageId);
          if (!file || file.relativePath.endsWith('missing.png')) throw 'IMAGE_STORAGE_FAILED';
          if (file.format === 'svg') return { source: '<svg><circle r="3"/></svg>' };
          return { url: Reflect.get(window, 'shortcutTest').picture ?? document.createElement('canvas').toDataURL() };
        }
        if (command === 'image_configure') {
          const { edit, check } = args;
          calls.push({command, edit, check, supplied: !!args.apiKey});
          if (edit.expectedRevision !== imageView.revision || (check && args.apiKey)) throw 'IMAGE_CONFIG_CONFLICT';
          if (check) return imageView;
          imageView = { ...imageView, needsKey: imageView.needsKey && edit.keyAction === 'keep', config: edit.config, revision: crypto.randomUUID(),
            hasApiKey: edit.keyAction === 'replace' || edit.keyAction === 'keep' && imageView.hasApiKey };
          return structuredClone(imageView);
        }
        if (command === 'image_generate') {
          calls.push({ command, ...args });
          const { scope, input, requestId: taskId } = args;
          if (input.prompt === '错位') return {taskId:'foreign',scope};
          const task = { scope, taskId, status: 'running', prompt: input.prompt, size: input.size, model: imageView.config.modelId, images: [] as any[] };
          pictures.unshift(task);
          release = () => {
            if (input.prompt === '下载失败示例') {
              Object.assign(task, { status: 'failed', error: 'IMAGE_DOWNLOAD_FAILED' });
            } else if (input.prompt === '多张结果') {
              task.status = 'succeeded';
              task.images = ['one.png', 'missing.png', 'two.png', 'shape.svg'].map(name => ({
                id: crypto.randomUUID(), bytes:117, format:name.split('.')[1], relativePath:`.LLSOAI/openapi-image-generation/images/${name}`,
              }));
              events.onmessage({type:'image',scope,id:taskId});
            } else {
              task.status = 'succeeded'; task.images = [{id:crypto.randomUUID(), bytes:117, format:'png', relativePath:'.LLSOAI/openapi-image-generation/images/river.png'}];
            }
            events.onmessage({type:'image',scope,id:taskId});
            // Separate native claim from task-list invalidation; history is the only chat source.
            deliver = () => {
              const id = `image-result-${taskId}`;
              if (messages.some(m => m.id === id)) return;
              messages.push({id, role:'user', createdAt:Date.now(), imageResult:structuredClone(task), segments:[{id:'body',kind:'text',text:'saved result'}]});
              states[0]!.queueVersion = ++version;
            };
            if (input.prompt !== '多张结果') deliver();
          };
          return structuredClone(task);
        }
        if (command === 'runtime_states') return structuredClone(states);
        if (command === 'load_preferences') return null;
        if (command === 'list_providers') return [{ id: providerId, needsKey:legacy, revision, baseUrl: 'https://fixture.invalid/v1', enabled: true, name: '隔离服务', protocol: 'anthropic', models: ['local', 'image-' + 'long-name-'.repeat(15)], defaultModel: 'local' }];
        if (command === 'load_area') return { ...args, imageTools: structuredClone(imageView), imageContext: 0, state: 'open', messages: structuredClone(messages.filter(m => m.imageResult.scope.chatArea === args.chatArea)), selection: { normal: null, taskFlow: null, compaction: null },
          policy: { reasoningEffort: 'auto', subagents: !!agents[args.chatArea], autoCompact: false, permissionMode: 'acceptEdits' }, draft: { text: '', attachments: [] },
          queue: { queueId: queues[args.chatArea as keyof typeof queues], version, paused, items: args.chatArea === 'main' ? structuredClone(items) : [] } };
        if (command === 'select_image_model' && args.revision === revision && args.model.providerId === providerId) return args.model;
        calls.push({ command, ...args });
        if (command === 'select_area_policy' && args.change.field === 'subagents') {
          agents[args.chatArea] = args.change.value;
          return { subagents: args.change.value };
        }
        if (command === 'submit_execution') {
          if (args.input.text === '/compact') throw '本区有未结束的任务，输入已保留。';
          const itemId = crypto.randomUUID(); const { input } = args;
          if (!input.workflow || input.chatArea !== 'main' || input.queueId !== queues.main) throw 'unexpected';
          items.push({ itemId, executionId: crypto.randomUUID(), state: 'unknown', taskFlow: true, flowDone: 1, plan: {
            title: '导航检查' + 'long-word-'.repeat(32), summary: '计划', tasks: ['检查导航', '修复手机端菜单的长文本换行' + 'long-title-'.repeat(6), '检查页面'].map((title, i) => ({
              title, id: `check-${i}`, description: title, status: i === 0 ? 'completed' : 'pending' })) }, text: input.text, revision: 2, sequence: 1, attachments: [] });
          paused = 'unknown'; version++;
          return { ...input, kind: 'saved', execution: null, itemId, version };
        }
        if (command === 'change_queue' && args.change.action === 'retryStep' && args.change.executionId === items[0].executionId) {
          items[0].state = 'waiting'; delete items[0].executionId; paused = 'manual'; version++; return;
        }
        if (command === 'change_queue' && args.change.action === 'clearFlow' && args.change.itemId === items[0].itemId) {
          items.pop(); paused = null; version++; return;
        }
        if (command === 'change_queue' && args.change.action === 'resumeFlow' && args.change.version === version &&
            args.change.itemId === items[0].itemId && args.change.revision === items[0].revision && args.change.stepId === 'check-1') {
          paused = null; version++; return;
        }
        throw 'unexpected';
      },
    } });
  }, {voice,legacy});
  await page.setViewportSize({ width: 1340, height: 840 }); await page.goto('/'); await page.locator('[data-area=main]').click();
  const frame = page.frameLocator('iframe'), dialog = page.locator('dialog.shortcut-dialog');
  const control = (role: string) => frame.locator(`[data-role=${role}]`);
  await expect(frame.locator('[data-cli-input]')).toBeVisible();
  const calls = () => page.evaluate(() => Reflect.get(window, 'shortcutTest').calls as any[]);
  return { frame, dialog, control, input: control('composer'), calls, errors };
}

test('Z09 unscheduled continuation preserves the explicit resume gate',async({page},info)=>{
  const {frame,control,input,calls,errors}=await open(page);
  await input.fill('@llsccai-task 检查导航');await input.press('Enter');
  await expect(control('task-flow-todo-panel')).toContainText('1/3');
  await page.evaluate(()=>{const f=Reflect.get(window,'shortcutTest');f.lostTicket=true;f.flowSnapshot('hold',1);});
  const note=frame.locator('[data-auto-continue]'),resume=frame.locator('[data-queue-action=pause]');
  await expect(note).toHaveText('自动继续未启动，请检查后继续。');
  for(const width of [760,320]){
    await page.setViewportSize({width:width===320?320:1310,height:820});await page.emulateMedia({colorScheme:width===320?'light':'dark'});
    await expect(note).toBeVisible();await resume.hover();
    expect(await note.evaluate(el=>{const v=el.closest('[data-chat-view]')!;return [v.clientWidth,el.scrollWidth-el.clientWidth];})).toEqual([width,0]);
    if(info.project.name==='chromium') await page.screenshot({path:info.outputPath(`auto-${width}.png`)});
  }
  await resume.press('Enter');await control('task-restore-dismiss').click();await expect(input).toHaveValue('');
  await resume.click();await control('task-restore-continue').click();await expect(input).toHaveValue(/taskId: "check-1"/);
  expect((await calls()).map(c=>c.command)).toEqual(['submit_execution']);expect(errors).toEqual([]);
});

test('CC continuation: countdown is read-only; stale and edited resume drafts cannot run', async ({page},info)=>{
  const {frame,control,input,calls,errors}=await open(page);
  const update=(reason:string,used:number)=>page.evaluate(([reason,used])=>Reflect.get(window,'shortcutTest').flowSnapshot(reason,used),[reason,used]);
  await page.setViewportSize({width:1040,height:760});await page.emulateMedia({colorScheme:'dark'});
  await input.fill('@llsccai-task 检查导航');await input.press('Enter');
  const flow=control('task-flow-todo-panel'), notice=control('flow-status');
  await expect(flow).toContainText('1/3');
  await update('retry',0);
  await expect(notice).toContainText('准备第 1/3 次续推');
  await expect(notice).toContainText('自动续推可能产生模型费用');
  await expect(frame.locator('[data-queue-action=remove]')).toHaveCount(0);
  await expect(frame.locator('[data-queue-action=stop]')).toHaveCount(0);
  await expect(frame.locator('[data-queue-action=pause]')).toBeEnabled();
  await flow.locator('button').click();await flow.locator('button').hover();
  await expect(flow.locator('.taskFlowTodoItem_07S1Yg')).toHaveCount(3);
  if(info.project.name==='chromium')await page.screenshot({path:info.outputPath('cc-wait.png')});
  await page.setViewportSize({width:320,height:760});await page.emulateMedia({colorScheme:'light'});
  await update('exhausted',3);
  await expect(notice).toHaveText('已暂停：连续 3 次续推未更新步骤');
  await expect(notice).toHaveCount(1); await expect(control('flow-countdown')).toHaveCount(0);
  await expect(flow.locator('button')).toHaveAttribute('aria-expanded','true');
  expect(await flow.evaluate(el=>el.scrollWidth-el.clientWidth)).toBeLessThanOrEqual(1);
  await flow.locator('button').click();
  await expect(flow).toContainText('1/3');await expect(notice).toBeVisible();
  const resume=frame.locator('[data-queue-action=pause]');await resume.hover();
  if(info.project.name==='chromium')await page.screenshot({path:info.outputPath('cc-held.png')});
  await resume.click(); await control('task-restore-dismiss').click();await expect(input).toHaveValue('');
  await resume.click(); await control('task-restore-continue').click();
  await expect(input).toHaveValue(/taskId: "check-1"/);
  const draft=await input.inputValue();
  const edited=draft.replace('check-1','2');await input.fill(edited);await input.press('Enter');
  await expect(control('chat-toast')).toContainText('队列已变化');await expect(input).toHaveValue(edited);
  await input.fill(draft);await update('hold',1);
  await expect(notice).toContainText('已用续推次数 1/3');
  await input.press('Enter');await expect(input).toHaveValue(draft);
  await expect(control('chat-toast')).toContainText('队列已变化');
  expect((await calls()).map(c=>c.command)).toEqual(['submit_execution']);
  expect(errors).toEqual([]);
});

test('R-L1 restore keeps the desktop clear-and-start action across live language changes', async ({page},info) => {
  const {frame,control,input,calls,errors} = await open(page);
  await page.evaluate(() => {
    const api = Reflect.get(window, '__TAURI_INTERNALS__'), invoke = api.invoke;
    api.invoke = (cmd:string, args:unknown) => cmd === 'save_preferences' ? Promise.resolve() : invoke(cmd,args);
  });
  await input.fill('@llsccai-task sample'); await input.press('Enter');
  await frame.locator('[data-queue-action=retry-step]').press('Enter');
  await expect(frame.locator('[data-queue-action=retry-step]')).toHaveCount(0);
  await frame.locator('[data-i18n=ccTaskFlow]').press('Space');
  const modal = control('task-restore'), clear = control('task-restore-clear');
  await expect(clear).toHaveText('清除并新建');
  const summary = await control('task-restore-summary').textContent();
  await page.locator('.gear-anchor > button').press('Enter'); await page.locator('[data-menu=settings]').press('Enter');
  const language = page.locator('[data-preference=language]');
  for (const [code,text] of Object.entries({'zh-tw':'清除並新建',en:'Clear and start new',ja:'消去して新規作成',ko:'지우고 새로 시작',fr:'Effacer et recommencer',de:'Löschen und neu starten','zh-cn':'清除并新建'})) {
    await language.focus(); await language.selectOption(code); await expect(frame.locator('html')).toHaveAttribute('lang',code);
    expect.soft(await clear.textContent()).toBe(text);
    await expect(clear).toBeEnabled(); await expect(control('task-restore-continue')).toBeEnabled();
    expect(await control('task-restore-summary').textContent()).toBe(summary);
    await expect(control('task-restore-progress')).toHaveText('1/3');
    await expect(language).toBeFocused();
    if (code === 'de') {
      await page.keyboard.press('Escape'); await page.setViewportSize({width:320,height:860});
      await clear.hover(); await clear.focus();
      await expect(clear).toBeInViewport({ratio:1});
      expect(await modal.evaluate(el => el.scrollWidth-el.clientWidth)).toBeLessThanOrEqual(1);
      await info.attach('z34-rl1-restore.png',{contentType:'image/png',body:await modal.screenshot({animations:'disabled'})});
      await page.setViewportSize({width:1340,height:840});
      await page.locator('.gear-anchor > button').press('Enter'); await page.locator('[data-menu=settings]').press('Enter');
    }
  }
  await page.keyboard.press('Escape'); expect(await calls()).toHaveLength(2);
  await clear.press('Enter'); await expect(modal).not.toBeVisible();
  await expect.poll(async () => (await calls()).at(-1)?.change?.action).toBe('clearFlow');
  expect(await calls()).toHaveLength(3); expect(errors).toEqual([]);
});

test('Z34 named context and recovery dialogs return to the keyboard trigger without dispatch', async ({page}) => {
  const {frame,control,input,calls,errors}=await open(page);
  const meter = control('token-meter');
  await meter.press('Enter');
  await expect(control('token-meter-popover')).toBeVisible();
  await expect.soft(control('token-meter-popover')).toHaveAccessibleName('上下文窗口',{timeout:1000});
  await page.keyboard.press('Escape'); await expect(meter).toBeFocused();
  await input.fill('@llsccai-task sample'); await input.press('Enter');
  await frame.locator('[data-queue-action=retry-step]').press('Enter');
  await expect(frame.locator('[data-queue-action=retry-step]')).toHaveCount(0);
  const trigger = frame.locator('[data-i18n=ccTaskFlow]');
  await trigger.press('Space');
  const dialog = control('task-restore');
  await expect(dialog).toBeVisible();
  await expect.soft(dialog).toHaveAccessibleName(await dialog.locator('h2').innerText(),{timeout:1000});
  await control('task-restore-dismiss').press('Enter'); await expect(trigger).toBeFocused();
  expect((await calls()).map(c=>c.command)).toEqual(['submit_execution','change_queue']);
  expect(errors).toEqual([]);
});

test('Workflow progress, guarded resume, area usage and safe local code preview', async ({ page }, info) => {
  const { frame, control, dialog, input, calls, errors } = await open(page);
  await page.emulateMedia({colorScheme:'dark'}); await page.setViewportSize({width:1040,height:715});
  await input.fill('检查导航和手机端菜单');
  const meter = control('token-meter'); await meter.hover(); await expect(meter).toHaveClass(/is-warn/);
  await meter.click(); await expect(control('token-meter-popover')).toBeVisible();
  await expect(control('token-meter-threshold')).toContainText('784,000');
  await expect(control('token-meter-compact')).toBeEnabled();
  await expect(control('token-meter-popover')).toHaveCSS('opacity', '1');
  if (info.project.name === 'chromium') await page.screenshot({path:info.outputPath('usage.png')});
  await page.keyboard.press('Escape'); await expect(control('token-meter-popover')).not.toBeVisible();
  const cc = frame.locator('[data-i18n=ccTaskFlow]'); await cc.hover(); await cc.click();
  const text = '@llsccai-task 检查导航和手机端菜单';
  await expect(input).toHaveValue(text); await cc.click(); await expect(input).toHaveValue(text);
  expect(await calls()).toHaveLength(0); await input.press('Enter'); await expect(input).toHaveValue('');
  const flow = control('task-flow-todo-panel'); await expect(flow).toContainText('1/3');
  await expect(flow.locator('button')).toHaveAttribute('aria-expanded','false');
  const batchToggle = frame.locator('[data-queue-action=toggle]');
  await batchToggle.click();
  await flow.locator('button').click();
  await expect(batchToggle).toHaveAttribute('aria-expanded','false');
  await batchToggle.click();
  await expect(flow.locator('button')).toHaveAttribute('aria-expanded','true');
  await expect(flow).toContainText('检查导航'); await expect(flow).toContainText('修复手机端菜单');
  await frame.locator('[data-queue-action=retry-step]').hover();
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('flow.png') });
  await page.setViewportSize({ width: 320, height: 760 });
  await expect(frame.locator('[data-queue-action=retry-step]')).toBeInViewport();
  await expect.poll(() => frame.locator('body').evaluate(e => e.scrollWidth - e.clientWidth)).toBeLessThanOrEqual(1);
  await flow.locator('button').click(); await expect(flow.locator('button')).toHaveAttribute('aria-expanded', 'false');
  await flow.locator('button').click(); await expect(flow.locator('button')).toHaveAttribute('aria-expanded', 'true');
  await page.setViewportSize({ width: 1340, height: 840 });
  await frame.locator('[data-queue-action=retry-step]').click();
  await expect(frame.locator('[data-queue-action=retry-step]')).toHaveCount(0);
  await expect(flow).toContainText('1/3'); expect((await calls()).map(c => c.command)).toEqual(['submit_execution','change_queue']);
  expect((await calls())[0].input).toMatchObject({ text, workflow: true, attachments: [] });
  await page.setViewportSize({width:320,height:760}); await cc.click();
  await expect(control('task-restore')).toBeVisible(); await expect(control('task-restore-continue')).toBeEnabled();
  await control('task-restore-clear').hover();
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('resume.png') });
  expect(await control('task-restore').evaluate(e=>e.scrollWidth-e.clientWidth)).toBeLessThanOrEqual(1);
  await control('task-restore-continue').click(); await expect(input).toHaveValue(/taskId: "check-1"/);
  expect(await calls()).toHaveLength(2); await input.press('Enter');
  await expect.poll(async()=>(await calls()).at(-1)?.change).toMatchObject({action:'resumeFlow',revision:2,stepId:'check-1'});
  await expect(control('token-meter-compact')).toBeDisabled();
  await page.setViewportSize({width:1340,height:840});
  await expect(control('code-preview-toggle')).toHaveCount(0);
  await page.getByRole('button', { name: '浏览器预览', exact: true }).click(); await expect(page.locator('#tool-preview')).toBeVisible();
  const code = '<script>throw new Error("never run")</script>\n<h1>River walks</h1>';
  const picker = page.locator('.source-preview input');
  await picker.setInputFiles({ name: 'site.html', mimeType: 'text/html', buffer: Buffer.from(code) });
  await expect(page.locator('.source-preview pre')).toHaveText(code); await expect(page.locator('.source-preview script')).toHaveCount(0);
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('preview.png') });
  await picker.setInputFiles({ name: 'binary.txt', mimeType: 'text/plain', buffer: Buffer.from([0xff,0xff]) });
  await expect(page.locator('.source-preview [role=alert]')).toBeVisible();
  await page.locator('[data-area=parallel]').click(); await expect(flow).toHaveCount(0);
  await control('context-usage').click(); await expect(control('token-meter-threshold')).toContainText('尚无用量');
  await expect(control('token-meter-compact')).toBeDisabled(); await expect(control('token-meter-popover')).toHaveCSS('opacity','1');
  if (info.project.name === 'chromium') await page.screenshot({path:info.outputPath('empty.png')});
  await page.keyboard.press('Escape');
  await control('voice-input').click(); await expect(dialog).toContainText('离线语音识别'); expect(errors).toEqual([]);
});

test('Image binding survives navigation, agent is isolated, dictation inserts only into the draft', async ({ page }, info) => {
  const { dialog, control, input, calls, errors } = await open(page, true);
  await input.fill('保留：'); await input.evaluate((el: HTMLTextAreaElement) => el.setSelectionRange(3,3));
  const voice = control('voice-input'); await voice.hover(); await voice.click();
  await dialog.getByText('开始本机听写').click(); await expect(dialog.locator('textarea')).toHaveValue('河畔散步');
  await expect(input).toHaveValue('保留：'); expect(await calls()).toHaveLength(0);
  await page.keyboard.press('Escape'); await expect(input).toHaveValue('保留：'); await voice.click();
  await dialog.getByText('开始本机听写').click(); await dialog.locator('.filled').click();
  await expect(input).toHaveValue('保留：河畔散步'); expect(await calls()).toHaveLength(0);
  const agents = control('subagents-toggle'); await expect(agents).not.toBeChecked();
  await agents.hover(); await agents.click(); await expect(agents).toBeEnabled(); await expect(agents).toBeChecked();
  await expect(dialog).toHaveCount(0); expect((await calls())[0]).toMatchObject({command:'select_area_policy',change:{field:'subagents',value:true}});
  await page.locator('[data-area=parallel]').click(); await expect(agents).not.toBeChecked();
  await page.locator('[data-area=main]').click(); await expect(agents).toBeChecked();
  await page.evaluate(url => { Reflect.get(window, 'shortcutTest').picture = url; }, await riverPng(page, true));
  const image = control('composer-image-chip'); await image.hover(); await image.click();
  const picker = page.locator('dialog.desktop-image');
  const save = picker.getByRole('button', { name: '保存配置' });
  await expect(picker.locator('[name=enabled]')).toBeChecked();
  await picker.locator('[name=providerModel]').click();
  await picker.getByRole('option',{name:/long-name/}).click();
  await save.click(); await expect(picker).toHaveCount(0);
  await expect(image).toHaveAttribute('title', /long-name/);
  await image.click(); await picker.getByText('生成图片',{exact:true}).first().click();
  await picker.locator('textarea').fill('河畔'); await picker.getByRole('button',{name:'生成图片'}).click();
  await expect(picker.locator('.image-picker__task')).toContainText('执行中');
  await page.keyboard.press('Escape'); await expect(picker).toHaveCount(0);
  await page.locator('[data-area=parallel]').click();
  await expect(page.frameLocator('iframe').locator('[data-cli-input]')).toBeVisible();
  await expect(image).toHaveAttribute('title', /long-name/);
  await image.click(); await picker.getByText('当前会话的图片任务').click();
  await expect(picker).toContainText('暂无图片任务');
  await page.evaluate(() => Reflect.get(window, 'shortcutTest').release());
  await expect(picker.locator('.image-picker__task')).toHaveCount(0);
  await expect(control('messages')).not.toContainText('river.png');
  await picker.getByRole('button', { name: '关闭',exact:true }).click(); await expect(picker).toHaveCount(0);
  await page.locator('[data-area=main]').click();
  const link = control('messages').getByRole('button',{name:/river.png/});
  await expect(link).toHaveCount(1);
  const thumbnail = link.locator('img');
  await expect(thumbnail).toBeVisible();
  await expect(thumbnail).toHaveJSProperty('naturalWidth', 600);
  await thumbnail.hover();
  await page.screenshot({path:info.outputPath('generated.png')});
  await page.setViewportSize({width:320,height:760});
  await thumbnail.scrollIntoViewIfNeeded();
  expect(await control('messages').evaluate(el => el.scrollWidth - el.clientWidth)).toBeLessThanOrEqual(1);
  await page.screenshot({path:info.outputPath('generated-narrow.png')});
  await thumbnail.click();
  await expect(page.locator('dialog.image-preview img')).toBeVisible(); await page.keyboard.press('Escape');
  await page.setViewportSize({width:1340,height:840});
  await image.click(); await picker.getByText('当前会话的图片任务').click();
  await expect(picker.locator('.image-picker__task')).toContainText('已完成');
  await picker.getByRole('button',{name:/打开图片/}).click(); await expect(page.locator('.image-preview img')).toBeVisible();
  await page.keyboard.press('Escape'); await expect(picker).toBeVisible();
  await picker.locator('summary').last().click(); await picker.locator('textarea').fill('错位');
  await picker.getByRole('button',{name:'生成图片'}).click(); await expect(picker.getByRole('alert')).toContainText('不符');
  await page.keyboard.press('Escape'); await expect(input).toHaveValue('保留：河畔散步');
  expect((await calls()).map(c => c.command)).toEqual(['select_area_policy','image_configure','image_generate','image_generate']);
  expect((await calls()).filter(c => c.command === 'image_generate').map(c => [c.scope.chatArea,c.input.prompt])).toEqual([['main','河畔'],['main','错位']]);
  await page.screenshot({path:info.outputPath('result.png')});
  expect(errors).toEqual([]);
});

test('Image results: duplicate notifications, multiple files, missing files and SVG source', async ({page}, info) => {
  const {control, input, calls, errors} = await open(page);
  await page.evaluate(url => { Reflect.get(window, 'shortcutTest').picture = url; }, await riverPng(page));
  await input.fill('草稿不变');
  const picker = page.locator('dialog.desktop-image');
  await control('composer-image-chip').click();
  await picker.getByText('生成图片', {exact:true}).first().click();
  await picker.locator('textarea').fill('多张结果');
  await picker.getByRole('button', {name:'生成图片'}).click();
  await expect(picker.locator('.image-picker__task')).toContainText('执行中');
  await page.keyboard.press('Escape');
  await page.evaluate(() => Reflect.get(window,'shortcutTest').release());
  const result = control('messages').locator('[data-id^="image-"]');
  await expect(result).toHaveCount(0);
  await page.evaluate(() => { const host = Reflect.get(window,'shortcutTest'); host.deliver(); host.deliver(); });
  await expect(result).toHaveCount(1);
  await expect(result).toHaveAttribute('data-role','user');
  await expect(result).toHaveAttribute('data-id', /^image-result-/);
  await expect(result.locator('.chat-image-preview img')).toHaveCount(2);
  await expect(result.locator('.chat-image-preview img').first()).toHaveAttribute('alt', 'one.png');
  await expect(result.locator('.chat-image-preview img').last()).toHaveAttribute('alt', 'two.png');
  await expect(result.locator('button.chat-image-file')).toHaveCount(2);
  await page.screenshot({path:info.outputPath('multiple.png')});
  await result.getByRole('button', {name:/missing.png/}).click();
  await expect(page.locator('dialog.image-preview [role=alert]')).toBeVisible(); await page.keyboard.press('Escape');
  await result.getByRole('button', {name:/shape.svg/}).click();
  await expect(page.locator('dialog.image-preview pre')).toContainText('<svg>');
  await expect(page.locator('dialog.image-preview img')).toHaveCount(0); await page.keyboard.press('Escape');
  const delivered = await result.getAttribute('data-id');
  await page.locator('[data-area=parallel]').click();
  await expect(control('messages').locator('[data-id^="image-"]')).toHaveCount(0);
  await page.locator('[data-area=main]').click();
  await expect(result).toHaveCount(1);
  await expect(result).toHaveAttribute('data-id', delivered!);
  await expect(result.locator('.chat-image-preview img')).toHaveCount(2);
  await expect(input).toHaveValue('草稿不变');
  expect((await calls()).filter(c=>c.command==='submit_execution')).toHaveLength(0);
  expect((await calls()).filter(c=>c.command==='image_generate')).toHaveLength(1); expect(errors).toEqual([]);
});

test('Image delivery failure: one localized result, task history and no repeated generation', async ({page}, info) => {
  const {control, calls, errors} = await open(page);
  await page.emulateMedia({colorScheme:'dark'});
  const chip = control('composer-image-chip'), picker = page.locator('dialog.desktop-image');
  await chip.hover(); await chip.click();
  await picker.getByText('生成图片', {exact:true}).first().click();
  await picker.locator('textarea').fill('下载失败示例');
  await picker.locator('input[value="1024x1024"]').fill('1024x1536');
  await picker.getByRole('button', {name:'生成图片'}).click();
  await expect(picker.locator('.image-picker__task')).toContainText('执行中');
  await page.keyboard.press('Escape');
  await page.evaluate(() => Reflect.get(window,'shortcutTest').release());
  const message = '上游已返回图片链接，但下载失败。请先核对上游结果，避免重复计费。';
  const failure = control('messages').locator('[data-role=user][data-id^="image-result-"]');
  await expect(failure).toHaveCount(1);
  await expect(failure).toContainText(message);
  expect((await failure.textContent())?.split(message)).toHaveLength(2);
  await expect(control('messages')).not.toContainText('IMAGE_');
  await expect(control('messages').getByRole('button',{name:/打开图片/})).toHaveCount(0);
  if (info.project.name === 'chromium') await page.screenshot({path:info.outputPath('delivery-failed.png')});
  await chip.click(); await picker.getByText('当前会话的图片任务').click();
  await page.setViewportSize({width:320,height:630}); await page.emulateMedia({colorScheme:'light'});
  const task = picker.locator('.image-picker__task');
  await expect(task).toContainText(message); await task.scrollIntoViewIfNeeded();
  for (const el of [task,picker,picker.locator('.image-picker__body')]) expect(await el.evaluate(e=>e.scrollWidth-e.clientWidth)).toBeLessThanOrEqual(1);
  if (info.project.name === 'chromium') await page.screenshot({path:info.outputPath('delivery-history.png')});
  await picker.locator('.image-picker__tasks').first().getByRole('button').click();
  await expect(task).toContainText(message);
  expect((await calls()).filter(c=>c.command==='image_generate')).toHaveLength(1);
  expect(errors).toEqual([]);
});

test('Image connection dialog: local checks, four formats, revision reload and independent credential',async({page},info)=>{
  const {control,calls,errors}=await open(page);
  await page.emulateMedia({colorScheme:'dark'}); await page.setViewportSize({width:1140,height:930});
  const chip=control('composer-image-chip'), picker=page.locator('dialog.desktop-image');
  const field=(name:string)=>picker.locator(`[name=${name}]`);
  const button=(name:string)=>picker.getByRole('button',{name,exact:true});
  await chip.click(); await expect(field('providerId')).toHaveText('隔离服务');
  await expect(field('providerModel')).toHaveText('local'); await expect(field('supportsPng')).toBeChecked();
  await field('providerId').focus(); await page.screenshot({path:info.outputPath('provider.png'),animations:'disabled'});
  await field('supportsPng').uncheck(); await button('本地检查').click();
  await expect(picker.getByRole('alert')).toContainText('至少启用'); expect(await calls()).toEqual([]);
  for (const name of ['supportsJpg','supportsGif','supportsSvg']) await field(name).check();
  await button('本地检查').click(); await expect(picker).toContainText('本地检查通过');
  await picker.getByText('独立配置',{exact:true}).click(); await expect(picker).toContainText('尚未检查');
  await field('baseUrl').fill('https://images.example.org/v1'); await field('customModel').fill('illustration');
  await field('noAuth').check(); await expect(field('apiKey')).toBeDisabled(); await field('noAuth').uncheck();
  await page.screenshot({path:info.outputPath('custom.png'),animations:'disabled'});
  await field('apiKey').fill('test-only-value'); await button('本地检查').click();
  expect((await calls()).at(-1)).toMatchObject({check:true,supplied:false,edit:{keyAction:'replace'}});
  await button('保存配置').click(); await expect(picker).toHaveCount(0);
  expect((await calls()).at(-1)).toMatchObject({check:false,supplied:true,edit:{config:{source:'custom',supportsPng:false,supportsJpg:true,supportsGif:true,supportsSvg:true}}});
  await expect(chip).toHaveAttribute('title',/illustration/); await chip.click();
  await expect(field('apiKey')).toHaveValue(''); await button('移除已保存密钥').click(); await expect(field('apiKey')).toBeDisabled();
  await button('撤销移除').click(); await expect(field('apiKey')).toBeEnabled();
  await field('customModel').fill('discard'); await picker.locator('.image-picker__reload').click(); await expect(field('customModel')).toHaveValue('illustration');
  await picker.getByText('已有提供商',{exact:true}).click();
  await page.setViewportSize({width:320,height:630});await page.emulateMedia({colorScheme:'light'});
  await field('providerModel').click(); await picker.getByRole('option',{name:/long-name/}).hover();
  await page.screenshot({path:info.outputPath('narrow.png'),animations:'disabled'});
  for(const el of [picker,picker.locator('.image-picker__body'),picker.getByRole('listbox')]) expect(await el.evaluate(e=>e.scrollWidth-e.clientWidth)).toBeLessThanOrEqual(1);
  await page.keyboard.press('Escape'); await expect(picker).toBeVisible(); await expect(button('保存配置')).toBeInViewport({ratio:1});
  await button('取消').click(); await expect(picker).toHaveCount(0);
  expect((await calls()).every(c=>c.command==='image_configure')).toBe(true); expect(errors).toEqual([]);
});

test('Task template, explicit new flow, and manual compaction preserve user intent', async ({page}, info) => {
  const {frame, input, control, calls, errors} = await open(page);
  await page.emulateMedia({colorScheme:'light'}); await page.setViewportSize({width:460,height:740});
  const cc = frame.locator('[data-i18n=ccTaskFlow]'); await cc.click();
  await expect(input).toHaveValue(/^@llsccai-task /); await input.press('Enter'); expect(await calls()).toEqual([]);
  await input.fill('草稿仍在'); await expect(control('chat-toast')).not.toHaveClass(/chat-toast--visible/, { timeout: 8000 }); await control('token-meter').click(); await control('token-meter-compact').hover();
  await expect(control('token-meter-compact')).toBeInViewport();
  if (info.project.name === 'chromium') await page.screenshot({path:info.outputPath('compact.png')});
  await control('token-meter-compact').click(); await expect(control('chat-toast')).toContainText('压缩失败');
  await expect(input).toHaveValue('草稿仍在'); await expect(input).toBeEnabled();
  expect((await calls())[0].input).toMatchObject({text:'/compact',attachments:[]});
  await cc.click(); await input.press('Enter'); await frame.locator('[data-queue-action=retry-step]').click();
  await expect(frame.locator('[data-queue-action=retry-step]')).toHaveCount(0);
  await cc.click(); await control('task-restore-clear').click(); await expect(input).toHaveValue(/^@llsccai-task /);
  await expect(control('task-flow-todo-panel')).toHaveCount(0); expect(errors).toEqual([]);
});


test('vault: image tool requires fresh keys without reusing legacy secrets', async ({page},info) => {
  const {control,calls,errors}=await open(page,false,true);
  const chip=control('composer-image-chip'), dialog=page.locator('dialog.desktop-image');
  await chip.click(); await expect(dialog).toContainText('请先在供应商设置中重新保存密钥。');
  await dialog.getByText('独立配置',{exact:true}).click();
  const key=dialog.locator('[name=apiKey]'); await expect(key).toHaveValue('');
  await expect(dialog.locator('[name=customModel]')).toHaveValue('old-image');
  await page.setViewportSize({width:320,height:660}); await key.hover();
  await expect(dialog).toContainText('请重新填写并保存密钥。');
  await page.screenshot({path:info.outputPath('vault-image.png')});
  expect(await dialog.evaluate(el=>el.scrollWidth-el.clientWidth)).toBeLessThanOrEqual(1);
  const save=dialog.getByRole('button',{name:'保存配置',exact:true});await save.click();
  await expect(dialog.getByRole('alert')).toHaveText('请重新填写并保存密钥。');expect(await calls()).toEqual([]);
  await key.fill('isolated-replacement');await save.click();await expect(dialog).toHaveCount(0);
  expect((await calls()).map(c=>c.command)).toEqual(['image_configure']);expect(errors).toEqual([]);
});
