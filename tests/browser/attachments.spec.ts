import { expect, test, type Locator, type Page } from '@playwright/test';

const png = 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=';

/** Isolate two desktop projections and delay the very first receipt. Rust tests cover the physical files and pipes. */
async function desktop(page: Page) {
  const errors: string[] = [];
  page.on('pageerror', error => errors.push(error.message));
  await page.addInitScript(image => {
    if (window !== top) return;
    const projectId = crypto.randomUUID(), providerId = crypto.randomUUID(), revision = crypto.randomUUID();
    const calls: any[] = [], items: any[] = [];
    let release: (() => void) | undefined;
    const main = { queueId: crypto.randomUUID(), paused: 'manual' as string | null, version: 2, items };
    const parallel = { queueId: crypto.randomUUID(), paused: null, version: 1, items: [] };
    const states = ['main', 'parallel'].map((chatArea, i) => ({ projectId, chatArea, generation: i+1, status: 'idle',
      conversationId: (i ? parallel : main).queueId, contextGeneration: 0,
      executionReady: true, failure: null, pid: 220+i, cwd: '/fixture/site', queueVersion: i ? 1 : 2 }));
    const messages = ['第一次布局检查', '侧栏与附件', '第二次布局检查'].map((text, i) => ({ id: `m-${i}`, role: i % 2 ? 'assistant' : 'user', createdAt: Date.now(), segments: [{ id: 'body', kind: 'text', text }] }));
    /** Increment the queue invalidation token exactly as an IPC refresh would observe it. */
    function bump() { states[0]!.queueVersion = ++main.version; }
    /** Echo only display names and resource identities. No uploaded bytes come back as part of a snapshot. */
    function resources(files: any[], previous: any[] = []) {
      return files.map(f => f.resourceId ? previous.find(a => a.resourceId === f.resourceId) :
        { name: f.name, resourceId: crypto.randomUUID(), image: f.name.endsWith('.png') });
    }
    Object.assign(window, { isTauri: true, mediaTest: { calls, release: () => release?.(),
      /** A damaged resource remains an editable row without an execution ID. */
      corrupt() { main.paused = 'attachment'; items[0].failureReason = 'attachment'; bump(); } },
      __TAURI_INTERNALS__: { transformCallback: () => 1, unregisterCallback: () => {},
        /** Refuse calls that cross the frozen project, area, queue, generation or editor revision. */
        async invoke(command: string, args: any) {
          if (command === 'list_projects') return { projects: [{ projectId, displayName: '附件验收', path: '/fixture/site', state: 'open', runtimes: structuredClone(states) }], setup: { finished: true } };
          if (command === 'runtime_states') return structuredClone(states);
          if (command === 'load_preferences') return null;
          if (command === 'list_providers') return [{ id: providerId, revision, protocol: 'anthropic', models: ['local/model'], defaultModel: 'local/model', enabled: true, name: '本机样例' }];
          if (command === 'load_area') return structuredClone({ ...args, state: 'open', messages: args.chatArea === 'main' ? messages : [],
            imageContext: states.find(s => s.chatArea === args.chatArea)!.contextGeneration,
            queue: args.chatArea === 'main' ? main : parallel, draft: { text: '', attachments: [] }, policy: { reasoningEffort: 'auto', autoCompact: false, permissionMode: 'acceptEdits' },
            selection: { normal: null, taskFlow: null, compaction: null } });
          calls.push({ command, ...structuredClone(args) });
          if (command === 'export_history') return args.chatArea === 'main' && args.projectId === projectId && args.labels.length === 6;
          const target = args.input ?? args.target;
          if (target.projectId !== projectId || target.chatArea !== 'main' || target.queueId !== main.queueId || target.generation !== states[0]!.generation) throw 'STALE';
          if (command === 'reset_context') {
            if (items.length) throw '当前区域仍有未结束的任务，上下文未重置。';
            if (main.version !== args.version) throw 'STALE';
            states[0]!.generation += 2;
            states[0]!.contextGeneration++;
            return structuredClone(states[0]);
          }
          if (command === 'submit_execution') {
            const { text, attachments, submissionId, draftRevision } = args.input;
            if (attachments.some((a: any) => a.name === 'bad.png')) throw '附件不可用，原稿已保留。请重新选择附件。';
            if (!release) await new Promise<void>(done => { release = done; });
            const itemId = crypto.randomUUID();
            items.push({ itemId, revision: 1, sequence: items.length+1, state: 'waiting', text, attachments: resources(attachments) });
            bump();
            return { projectId, chatArea: 'main', generation: target.generation, queueId: main.queueId, kind: 'saved', submissionId, draftRevision, itemId, version: main.version, execution: null };
          }
          const change = args.change ?? args;
          const row = items.find(item => item.itemId === change.itemId && item.revision === change.revision);
          if (!row) throw 'STALE';
          if (command === 'preview_attachment' && row.attachments.some((a: any) => a.resourceId === args.resourceId)) return `data:image/png;base64,${image}`;
          if (command !== 'change_queue') throw command;
          if (change.action === 'begin') row.state = 'editing';
          else if (change.action === 'remove') items.splice(items.indexOf(row), 1);
          else if (change.action === 'save') {
            if (change.attachments.some((a: any) => a.name === 'bad.png')) throw '附件不可用，原稿已保留。请重新选择附件。';
            row.attachments = resources(change.attachments, row.attachments); row.text = change.text;
            row.state = 'waiting'; delete row.failureReason; main.paused = 'manual';
          } else throw 'STALE';
          row.revision++; bump();
        },
      },
    });
  }, png);
  await page.setViewportSize({ width: 1120, height: 810 });
  await page.emulateMedia({ colorScheme: 'dark' });
  await page.goto('/'); await page.locator('[data-area=main]').click();
  const chat = page.frameLocator('iframe');
  await expect(chat.locator('[data-cli-input]')).toBeVisible();
  const role = (name: string) => chat.locator(`[data-role=${name}]`);
  const action = (name: string) => chat.locator(`[data-queue-action=${name}]`);
  const calls = () => page.evaluate(() => Reflect.get(window, 'mediaTest').calls as any[]);
  /** Click the visible menu, not a private handler, for every history action. */
  async function menu(name: string) {
    await page.getByRole('button', { name: '聊天菜单' }).click();
    await page.getByRole('button', { name }).click();
  }
  return { errors, chat, role, action, calls, menu, queue: role('task-queue'), draft: role('composer') };
}

/** Open a browser file chooser through the composer or a waiting row editor. */
async function pick(page: Page, trigger: Locator, name: string) {
  const next = page.waitForEvent('filechooser');
  await trigger.click();
  const raster = name.endsWith('.png');
  await (await next).setFiles({ name, mimeType: raster ? 'image/png' : 'text/plain',
    buffer: raster && name !== 'bad.png' ? Buffer.from(png, 'base64') : Buffer.from('fixture text') });
}

/** Use actual File and DataTransfer objects without changing the machine's clipboard or opening a path. */
async function transfer(draft: Locator, kind: 'paste' | 'drop') {
  await draft.evaluate((el, { kind, png }) => {
    const data = new DataTransfer();
    data.items.add(new File([Uint8Array.from(atob(png), c => c.charCodeAt(0))], `${kind}.png`, { type: 'image/png' }));
    const e = new Event(kind, { bubbles: true, cancelable: true });
    Object.defineProperty(e, kind === 'paste' ? 'clipboardData' : 'dataTransfer', { value: data });
    el.dispatchEvent(e);
  }, { kind, png });
}

test('attachments: two images, delayed receipt, file chooser, preview and failed replacement retain the draft', async ({ page }, info) => {
  const { errors, chat, role, action, calls, menu, queue, draft } = await desktop(page);
  const chips = role('attachments').locator('.attachment-pill');
  await transfer(draft,'paste'); await transfer(draft,'drop');
  await expect(chips).toHaveCount(2);
  await role('send').click();
  await expect.poll(async () => (await calls()).filter(c => c.command === 'submit_execution').length).toBe(1);
  await expect(chips).toHaveCount(2); await expect(queue.locator('li')).toHaveCount(0);
  await page.evaluate(() => Reflect.get(window, 'mediaTest').release());
  await expect(chips).toHaveCount(0); await expect(action('preview')).toHaveCount(2);
  const first = (await calls()).find(c => c.command === 'submit_execution').input;
  expect(first.text).toBe(''); expect(first.attachments).toEqual([{ name: 'paste.png', base64: png }, { name: 'drop.png', base64: png }]);
  await action('preview').first().click();
  await expect(queue.locator('.task-queue__preview img')).toHaveJSProperty('naturalWidth', 1);
  await action('preview').first().click();
  await menu('重置上下文'); await expect(page.locator('.layout-notice')).toContainText('上下文未重置');
  await page.evaluate(() => Reflect.get(window, 'mediaTest').corrupt());
  await expect(queue.locator('[data-attachment-error]')).toContainText('附件缺失或损坏');
  await expect(action('pause')).toHaveCount(0);
  await action('toggle').click(); await expect(queue.locator('[data-attachment-error]')).toBeVisible(); await action('toggle').click();
  await page.setViewportSize({ width: 320, height: 780 });
  await action('begin').hover();
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('damage.png') });
  await action('begin').click(); await action('remove-attachment').last().click();
  await pick(page, action('pick'), 'bad.png'); await queue.locator('textarea').fill('更新说明');
  await action('save').click(); await expect(role('chat-toast')).toContainText('原稿已保留');
  await expect(queue.locator('textarea')).toHaveValue('更新说明'); await expect(queue).toContainText('bad.png');
  await action('remove-attachment').last().click();
  const long = '长文件名-'.repeat(12) + 'new.png';
  await pick(page, action('pick'), long);
  await queue.locator('.attachment-pill').last().hover(); await expect(queue.locator('.attachment-pill').last()).toHaveAttribute('title', long);
  await expect(action('remove-attachment').last()).toBeInViewport({ ratio: 0.95 });
  await action('save').click(); await expect(queue.locator('[data-state=waiting]')).toContainText(long);
  await expect(action('pause')).toHaveText('继续'); await expect(queue.locator('[data-attachment-error]')).toHaveCount(0);
  const save = (await calls()).filter(c => c.change?.action === 'save');
  expect(save).toHaveLength(2); expect(save[1].change.attachments).toEqual([{ resourceId: expect.any(String) }, { name: long, base64: png }]);
  await page.emulateMedia({ colorScheme: 'light' });
  await pick(page, role('attach-file'), 'note.md'); await draft.fill('请核对'); await transfer(draft, 'paste');
  await role('context-toggle').click(); await role('context-toggle').click();
  await expect(chips).toHaveCount(2); await role('attach-file').hover();
  expect(await chat.locator('body').evaluate(el => el.scrollWidth - el.clientWidth)).toBeLessThanOrEqual(1);
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('narrow.png') });
  await draft.press('Enter'); await expect(chips).toHaveCount(0);
  const rows = (await calls()).filter(c => c.command === 'submit_execution');
  expect(rows).toHaveLength(2); expect(rows[1].input.attachments[0]).toEqual({ name: 'note.md', base64: Buffer.from('fixture text').toString('base64') });
  expect(errors).toEqual([]);
});

test('history: search and locate, native export and area reset preserve both drafts and original transcript', async ({ page }, info) => {
  const { chat, draft, calls, errors, menu, role } = await desktop(page);
  await page.locator('[data-area=parallel]').click();
  // The empty iframe exists before its native port is bound. A drop is meaningful only after admission.
  await expect(chat.locator('[data-cli-input]')).toBeVisible();
  await expect(role('messages')).toContainText('暂无历史记录');
  await draft.fill('并行草稿'); await transfer(draft, 'drop'); await expect(role('attachments')).toContainText('drop.png');
  await page.locator('[data-area=main]').click(); await expect(role('messages')).toContainText('第一次布局检查');
  await draft.fill('主区草稿'); await pick(page, role('attach-file'), 'bad.png'); await draft.press('Enter');
  await expect(role('chat-toast')).toContainText('原稿已保留'); await expect(draft).toHaveValue('主区草稿');
  await expect(role('attachments')).toContainText('bad.png'); await role('context-clear').click();
  const trigger = page.getByRole('button', { name: '聊天菜单' });
  await trigger.press('Enter'); await page.getByRole('button',{name:'重置上下文'}).press('Space');
  await expect(page.locator('.layout-notice')).toContainText('已重置当前区域'); await expect(trigger).toBeFocused();
  await expect(role('messages')).toContainText('第一次布局检查'); await expect(draft).toHaveValue('主区草稿');
  await menu('搜索记录');
  const field = page.getByRole('textbox', { name: '搜索记录' });
  await field.fill('并行草稿'); await expect(page.locator('.history-search output')).toHaveText('0/0');
  await field.fill('布局检查'); await expect(page.locator('.history-search output')).toHaveText('1/2');
  await field.press('Enter'); await expect(chat.locator('[data-history-match]')).toHaveAttribute('data-id','m-2');
  await expect(chat.locator('[data-history-match]')).toBeInViewport(); await page.getByRole('button',{ name:'上一条' }).hover();
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('history.png') });
  await field.press('Shift+Enter'); await expect(chat.locator('[data-history-match]')).toHaveAttribute('data-id','m-0');
  await field.press('Escape'); await expect(chat.locator('[data-history-match]')).toHaveCount(0);
  await menu('导出 Markdown'); await expect(page.locator('.layout-notice')).toContainText('Markdown 已导出');
  await expect(trigger).toBeFocused();
  await expect(role('messages')).toContainText('第一次布局检查'); await expect(draft).toHaveValue('主区草稿');
  await page.locator('[data-area=parallel]').click(); await expect(draft).toHaveValue('并行草稿'); await expect(role('attachments')).toContainText('drop.png');
  await page.locator('[data-area=main]').click(); await expect(draft).toHaveValue('主区草稿'); await expect(role('attachments')).toBeHidden();
  const actions = await calls();
  expect(actions.filter(c => c.command === 'reset_context').map(c => c.target.chatArea)).toEqual(['main']);
  const exported = actions.find(c => c.command === 'export_history');
  expect(exported.chatArea).toBe('main'); expect(Object.keys(exported).sort()).toEqual(['chatArea','command','labels','projectId']);
  expect(errors).toEqual([]);
});
