import { expect, test, type Page } from '@playwright/test';
import type { Execution, RuntimeState } from '../../src/shell/projects';

/** Two same-name projects, four independent event streams. Only desktop IPC is simulated. */
async function workspace(page: Page) {
  const errors: string[] = [];
  page.on('pageerror', e => errors.push(e.message));
  await page.addInitScript(() => {
    if (window !== top) return;
    const providerId = crypto.randomUUID(), revision = crypto.randomUUID();
    const projects = ['first', 'second'].map(parent => ({ projectId: crypto.randomUUID(),
      displayName: 'website', path: `/work/${parent}/website`, state: 'open' }));
    const submissions: string[] = [], answers: string[] = [], unexpected: string[] = [];
    const channels = new Map<string, { onmessage: (packet: object) => void }>();
    type Lane = { runtime: RuntimeState; queueId: string; itemId: string; text: string; events: object[] };
    const lanes = new Map<string, Lane>();
    for (const project of projects) for (const chatArea of ['main', 'parallel'] as const) {
      const generation = lanes.size + 1;
      lanes.set(`${project.projectId}:${chatArea}`, {
        runtime: { projectId: project.projectId, chatArea, generation, pid: 400 + generation, cwd: project.path,
          executionReady: true, failure: null, status: 'idle', queueVersion: 1 },
        queueId: crypto.randomUUID(), itemId: crypto.randomUUID(), text: '', events: [],
      });
    }
    const states = () => Array.from(lanes.values(), lane => structuredClone(lane.runtime));
    const key = (target: Pick<Execution, 'projectId' | 'chatArea'>) => `${target.projectId}:${target.chatArea}`;
    let release: (() => void) | undefined, released = false;
    function emit(lane: Lane, event: { type: string; [name: string]: unknown }) {
      const owner = lane.runtime.execution!;
      const packet = { owner, event, sequence: lane.events.length + 1 };
      lane.events.push(packet);
      if (event.type === 'question') lane.runtime.waitingFor = 'question';
      if (event.type === 'closed') delete lane.runtime.waitingFor;
      if (event.type === 'terminal') Object.assign(lane.runtime, { status: 'idle', queueVersion: 3, outcome: event.outcome });
      channels.get(owner.executionId)?.onmessage(packet);
    }
    Object.assign(window, { isTauri: true, usability: {
      result: () => ({ submissions, answers, unexpected, released }),
      release: () => release?.(),
      push: (area: string, event: { type: string }) => emit(lanes.get(`${projects[0]!.projectId}:${area}`)!, event),
    }, __TAURI_INTERNALS__: {
      transformCallback: () => 1, unregisterCallback: () => {},
      async invoke(command: string, args: any) {
        if (command === 'list_projects') return { setup: { finished: true }, projects: projects.map(p => ({ ...p,
          runtimes: states().filter(s => s.projectId === p.projectId) })) };
        if (command === 'load_preferences') return null;
        if (command === 'runtime_states') return states();
        if (command === 'list_providers') return [{ id: providerId, revision, name: '本机样例', enabled: true,
          protocol: 'anthropic', models: ['local/check'], defaultModel: 'local/check' }];
        const target = args?.input ?? args?.execution ?? args;
        const lane = target && lanes.get(key(target));
        if (!lane) { unexpected.push(command); throw new Error('Missing destination'); }
        const { runtime, itemId, queueId } = lane;
        const { projectId, chatArea, generation, execution } = runtime;
        if (command === 'load_area') return { projectId, chatArea, state: 'open', messages: [],
          selection: { normal: null, taskFlow: null, compaction: null }, draft: { text: '', attachments: [] },
          policy: { reasoningEffort: 'auto', permissionMode: 'acceptEdits', autoCompact: false },
          queue: { queueId, version: runtime.queueVersion, paused: null, items: runtime.status === 'running' ? [
            { itemId, executionId: execution!.executionId, revision: 1, sequence: 1, state: 'running', text: lane.text, attachments: [] }] : [] } };
        if (command === 'submit_execution') {
          const { text, submissionId, draftRevision } = target;
          submissions.push(`${runtime.cwd}:${chatArea}:${text}`);
          if (execution || target.queueId !== queueId || target.generation !== generation || target.providerId !== providerId || target.revision !== revision) {
            unexpected.push(command); throw new Error('Unexpected submission');
          }
          lane.text = text;
          runtime.execution = { projectId, chatArea, generation, executionId: crypto.randomUUID() };
          runtime.status = 'running'; runtime.queueVersion = 2;
          if (text === '延迟确认') {
            await new Promise<void>(resolve => { release = resolve; });
            released = true;
          }
          return { projectId, chatArea, generation, execution: runtime.execution, queueId, itemId, submissionId, draftRevision, version: 2, kind: 'saved' };
        }
        if (execution && target.executionId === execution.executionId && target.generation === generation) {
          if (command === 'watch_execution') {
            channels.set(execution.executionId, args.events);
            for (const packet of lane.events) args.events.onmessage(packet);
            return;
          }
          if (command === 'answer_execution' && runtime.waitingFor === 'question') {
            answers.push(`${runtime.cwd}:${chatArea}:${args.requestId}:${args.decision.replies[0].choices[0]}`);
            const result = { requestId: args.requestId, resolution: 'single' };
            emit(lane, { type: 'closed', ...result });
            return { execution, ...result };
          }
        }
        unexpected.push(command); throw new Error('Unexpected IPC');
      },
    } });
  });
  await page.setViewportSize({ width: 1310, height: 830 });
  await page.goto('/');
  const site = (parent: string) => page.locator(`[data-project="/work/${parent}/website"]`);
  const chat = page.frameLocator('iframe');
  const draft = chat.locator('[data-role=composer]');
  const stop = chat.locator('[data-queue-action=stop]');
  const messages = chat.locator('[data-role=messages]');
  async function select(parent: string, area = 'main') {
    const button = site(parent).locator(`[data-area=${area}]`);
    await button.click();
    await expect(button).toHaveAttribute('aria-current', 'page');
    await expect(chat.locator('[data-cli-input]')).toBeVisible();
    await expect(chat.locator('[data-role=composer-normal-chip]')).toContainText('local/check');
  }
  const push = (area: string, event: object) => page.evaluate(([a,e]) => Reflect.get(window, 'usability').push(a, e), [area, event]);
  const result = () => page.evaluate(() => Reflect.get(window, 'usability').result());
  await select('first');
  return { site, select, push, result, chat, draft, messages, stop, errors };
}

test('Usability: finish parallel work, fold and return to the original unanswered question', async ({ page }, info) => {
  const { site, select, push, result, chat, draft, messages, stop, errors } = await workspace(page);
  const first = site('first');
  const statuses = first.locator('.small-status');
  const identities = () => statuses.evaluateAll(rows => rows.map(row => row.getAttribute('title')?.split(' · ').slice(1)));
  const before = await identities();
  expect(before).toEqual([['PID 401','/work/first/website'], ['PID 402','/work/first/website']]);
  await draft.fill('调整导航'); await draft.press('Enter'); await expect(stop).toBeVisible();
  await push('main', { type: 'question', requestId: 'width', questions: [{ question: '选择布局', options: [{ label: '顶部' }, { label: '抽屉' }] }] });
  const dialog = chat.locator('.ask-modal');
  await expect(dialog).toContainText('选择布局'); await expect(statuses).toHaveText(['待回答','空闲']);
  await select('first', 'parallel'); await expect(dialog).toHaveCount(0);
  await draft.fill('检查桌面布局'); await draft.press('Enter'); await expect(stop).toBeVisible();
  await expect(statuses).toHaveText(['待回答','运行中']);
  await push('parallel', { type: 'text', segment: 0, delta: '桌面基线一致' });
  await push('parallel', { type: 'terminal', outcome: 'succeeded' });
  await expect(stop).toHaveCount(0); await expect(statuses).toHaveText(['待回答','空闲']);
  await expect(messages).toContainText('桌面基线一致'); await expect(messages).not.toContainText('调整导航');
  const fold = first.locator('.disclosure'); await fold.hover();
  await page.screenshot({ path: info.outputPath('parallel.png') });
  await fold.click(); await expect(statuses.first()).toBeHidden(); await fold.click();
  await expect(statuses).toHaveText(['待回答','空闲']); expect(await identities()).toEqual(before);
  await select('first'); await expect(dialog).toContainText('选择布局');
  await expect(messages).toContainText('调整导航'); await expect(messages).not.toContainText('桌面基线一致');
  await dialog.locator('[data-label="抽屉"]').click();
  await dialog.locator('.ask-modal__btn--primary').click(); await expect(dialog).toHaveCount(0);
  await push('main', { type: 'terminal', outcome: 'succeeded' }); await expect(stop).toHaveCount(0);
  expect(await result()).toMatchObject({ submissions: ['/work/first/website:main:调整导航','/work/first/website:parallel:检查桌面布局'],
    answers: ['/work/first/website:main:width:1'], unexpected: [] });
  expect(errors).toEqual([]);
});

test('Usability: search paste, repeated navigation, old output and delayed receipt cannot affect the current draft', async ({ page }, info) => {
  const { select, push, result, chat, draft, messages, stop, errors } = await workspace(page);
  await draft.fill('原项目输出'); await draft.press('Enter'); await expect(stop).toBeVisible();
  for (let i = 0; i < 3; i++) {
    await select('second'); await expect(stop).toHaveCount(0);
    await select('first', 'parallel'); await expect(messages).toContainText('暂无历史记录');
  }
  await draft.fill('延迟确认'); await draft.press('Enter');
  await expect.poll(async () => (await result()).submissions).toHaveLength(2);
  await select('second'); await draft.fill('只属于第二个项目');
  const search = page.getByRole('textbox', { name: '搜索项目' });
  await search.click();
  await expect(search).toBeFocused();
  // A synthetic event checks bubbling only. insertText performs the edit without reading a real clipboard.
  await search.evaluate(el => {
    const data = new DataTransfer(); data.setData('text/plain', 'second');
    const paste = new Event('paste', { bubbles: true, cancelable: true });
    Object.defineProperty(paste, 'clipboardData', { value: data }); el.dispatchEvent(paste);
  });
  await page.keyboard.insertText('second'); await expect(page.locator('[data-project]')).toHaveCount(1);
  await push('main', { type: 'text', segment: 0, delta: '旧项目迟到的内容' });
  await page.evaluate(() => Reflect.get(window, 'usability').release());
  await expect.poll(async () => (await result()).released).toBe(true);
  await search.press('Escape'); await expect(page.locator('[data-project]')).toHaveCount(2);
  await expect(draft).toHaveValue('只属于第二个项目'); await expect(chat.locator('.attachment-pill')).toHaveCount(0);
  await expect(messages).toContainText('暂无历史记录'); await expect(messages).not.toContainText('旧项目迟到的内容');
  await expect(stop).toHaveCount(0); await expect(chat.locator('[data-state=running]')).toHaveCount(0);
  await page.screenshot({ path: info.outputPath('receipt.png') });
  await select('first'); await expect(messages).toContainText('旧项目迟到的内容');
  expect((await result()).submissions).toEqual(['/work/first/website:main:原项目输出','/work/first/website:parallel:延迟确认']);
  expect((await result()).unexpected).toEqual([]); expect(errors).toEqual([]);
});
