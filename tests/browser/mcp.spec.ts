import { expect, test, type Page } from '@playwright/test';

/** Bind a real desktop shell and shared chat frame to an isolated native IPC double. No real file or credential is used. */
async function desktop(page: Page) {
  const errors: string[] = [];
  page.on('pageerror', e => errors.push(e.message));
  await page.addInitScript(() => {
    if (window !== top) return;
    const projectId = crypto.randomUUID(), providerId = crypto.randomUUID(), revision = crypto.randomUUID();
    const calls: any[] = [];
    const states = ['main','parallel'].map((chatArea,i) => ({ projectId, chatArea, generation: i+1, pid: i+701, cwd: '/demo/site', status: 'idle', executionReady: true, queueVersion: 1 }));
    const tool = { name: 'read_note_' + 'fixture_'.repeat(10), description: '只读取隔离样例中的网站标题，不修改网站。', inputSchema: { type: 'object', required: ['key'], properties: { key: { type: 'string' } } } };
    let installing = false, release: (() => void) | undefined, approved = '', fail = false;
    Object.assign(window, { isTauri: true, mcpTest: { calls, fail: () => { fail = true; }, release: () => release?.() },
      __TAURI_INTERNALS__: { transformCallback: () => 1, unregisterCallback: () => {},
        /** Never use the submitted token as a fixture result or include it in the call log. */
        async invoke(command: string, args: any) {
          if (command === 'list_projects') return { setup: { finished: true }, projects: [{ projectId, path: '/demo/site', displayName: '隔离网站', state: 'open', runtimes: states }] };
          if (command === 'runtime_states') return states;
          if (command === 'load_preferences') return null;
          if (command === 'list_providers') return [{ id: providerId, revision, enabled: true, name: '本机服务', protocol: 'anthropic', models: ['local'], defaultModel: 'local' }];
          if (command === 'load_area') return { ...args, state: 'open', messages: [], selection: { normal: null, taskFlow: null, compaction: null },
            policy: { reasoningEffort: 'auto', autoCompact: false, permissionMode: 'acceptEdits' }, draft: { text: '', attachments: [] }, queue: { queueId: args.chatArea, version: 1, paused: null, items: [] } };
          calls.push({ command, scope: args.scope, kind: args.connection?.kind, install: args.connection?.install, allow: args.allow, id: args.id });
          if (args.scope?.projectId !== projectId || !args.scope.sessionId) throw 'stale';
          if (command === 'mcp_select') return { name: '/fixture/' + 'long-server-name-'.repeat(12) + '/cli.mjs', javascript: true, install: { component:'node', source:'nodejs.org', version:'22.22.0', bytes:49923798 } };
          if (command === 'mcp_connect') {
            if (args.connection.kind === 'local') { installing = true; await new Promise<void>(done => { release = done; }); installing = false; }
            return [tool];
          }
          if (command === 'mcp_disconnect') { if (installing) release?.(); return; }
          if (command === 'mcp_prepare') {
            if (args.arguments?.key !== 'site') throw 'invalid';
            approved = crypto.randomUUID(); return { id: approved, name: args.name, arguments: args.arguments };
          }
          if (command === 'mcp_decide') {
            if (!approved || approved !== args.id || args.arguments || args.name) throw 'stale';
            approved = '';
            if (fail) throw 'offline';
            return args.allow ? { kind: 'result', text: 'River walks\n<img src=x onerror=alert(1)>' } : { kind: 'denied' };
          }
          throw 'unexpected';
        },
      },
    });
  });
  await page.emulateMedia({ colorScheme: 'dark' });
  await page.setViewportSize({ width: 1310, height: 800 });
  await page.goto('/'); await page.locator('[data-area=main]').click();
  const chat = page.frameLocator('iframe');
  await expect(chat.locator('[data-cli-input]')).toBeVisible();
  const draft = chat.locator('[data-role=composer]'), trigger = chat.locator('[data-role=mcp-tools]');
  const panel = page.locator('.mcp-panel');
  const calls = () => page.evaluate(() => Reflect.get(window, 'mcpTest').calls as any[]);
  const button = (name: string) => panel.getByRole('button', { name, exact: true });
  return { chat, draft, trigger, panel, calls, button, errors };
}

test('MCP: open without activation, cancel before and during install, retain draft, selection and attachment', async ({ page }, info) => {
  const { chat, draft, trigger, panel, calls, button, errors } = await desktop(page);
  await draft.fill('保留输入和选区');
  const chooser = page.waitForEvent('filechooser');
  await chat.locator('[data-role=attach-file]').click();
  await (await chooser).setFiles({ name: 'sample.md', mimeType: 'text/plain', buffer: Buffer.from('local') });
  await expect(chat.locator('[data-role=attachments]')).toContainText('sample.md');
  await draft.evaluate((el: HTMLTextAreaElement) => el.setSelectionRange(1, 4));
  await trigger.hover(); await trigger.click(); await expect(panel).toContainText('主工作区');
  expect(await calls()).toEqual([]);
  await panel.getByText('远程服务 · HTTP').hover();
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('picker.png') });
  await panel.getByText('本地程序 · stdio').click();
  await expect(panel).toContainText('22.22.0'); await expect(panel).toContainText('49.9 MB');
  expect((await calls()).map(c => c.command)).toEqual(['mcp_select']);
  await page.setViewportSize({ width: 320, height: 740 }); await page.emulateMedia({ colorScheme: 'light' });
  await panel.locator('.mcp-service').hover(); await expect(panel.locator('.mcp-service')).toHaveAttribute('title', /cli.mjs$/);
  expect(await panel.locator('.mcp-service').evaluate(el => el.scrollHeight - el.clientHeight)).toBeLessThanOrEqual(1);
  await button('取消').hover(); await expect(button('安装并配置')).toBeInViewport({ ratio: 1 });
  expect(await panel.evaluate(e => e.scrollWidth - e.clientWidth)).toBeLessThanOrEqual(1);
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('install.png') });
  await button('取消').click(); await expect(panel).not.toContainText('22.22.0');
  await panel.getByText('本地程序 · stdio').click(); await button('安装并配置').click();
  await expect(panel).toContainText('正在安装 Node.js'); await button('取消').click();
  await expect(panel).toContainText('本地程序 · stdio'); await page.keyboard.press('Escape');
  await expect(panel).toHaveCount(0); await expect(draft).toHaveValue('保留输入和选区');
  expect(await draft.evaluate((el: HTMLTextAreaElement) => [el.selectionStart, el.selectionEnd])).toEqual([1,4]);
  await expect(chat.locator('[data-role=attachments]')).toContainText('sample.md');
  await expect(chat.locator('[data-role=user]')).toHaveCount(0);
  const events = await calls();
  expect(events.filter(c => c.command === 'mcp_connect').map(c => c.install)).toEqual([true]);
  expect(events.filter(c => !c.command.startsWith('mcp_') || c.command === 'mcp_decide')).toEqual([]);
  expect(errors).toEqual([]);
});

test('MCP: remote read-only review, denial, single approval, text output, disconnect and shared settings', async ({ page }, info) => {
  const { draft, trigger, panel, calls, button, errors } = await desktop(page);
  await draft.fill('不要发送'); await trigger.click(); await panel.getByText('远程服务 · HTTP').click();
  await panel.locator('input[type=url]').fill('https://example.invalid/mcp');
  await panel.locator('input[type=password]').fill('test-only');
  await expect(panel).not.toContainText('Node.js'); await button('连接并查看工具').click();
  await panel.locator('summary').click(); await expect(panel.locator('pre')).toContainText('required');
  await panel.locator('textarea').fill('bad'); await button('核对调用').click(); await expect(panel.getByRole('alert')).toHaveCount(1);
  await panel.locator('textarea').fill('{"key":"site"}'); await button('核对调用').click();
  await expect(panel).toContainText('只读'); await expect(panel).not.toContainText('test-only'); await expect(panel.locator('textarea')).toHaveCount(0);
  expect((await calls()).map(c => c.command)).toEqual(['mcp_connect','mcp_prepare']);
  await button('拒绝').click(); await expect(panel).toContainText('已拒绝，未调用工具。');
  await button('返回列表').click(); await button('核对调用').click(); await button('允许一次').hover();
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('approval.png') });
  await button('允许一次').click(); await expect(panel.locator('pre')).toContainText('River walks'); await expect(panel.locator('img')).toHaveCount(0);
  await button('返回列表').click(); await button('核对调用').click();
  await page.evaluate(() => Reflect.get(window, 'mcpTest').fail()); await button('允许一次').click();
  await expect(panel.getByRole('alert')).toHaveText('工具连接中断，未自动重试。');
  await page.keyboard.press('Escape'); await expect(draft).toHaveValue('不要发送');
  const rows = await calls();
  expect(rows.filter(c => c.command === 'mcp_decide').map(c => c.allow)).toEqual([false, true, true]);
  expect(rows.filter(c => c.command === 'mcp_select' || c.command === 'submit_execution')).toHaveLength(0);
  expect(rows.every(c => c.scope.chatArea === 'main')).toBe(true);
  await page.locator('[data-area=parallel]').click(); await page.locator('.gear-anchor > button').click(); await page.locator('[data-menu=settings]').click();
  await page.locator('[data-category=mcp]').click(); await expect(panel).toContainText('并行任务区');
  await expect(panel).not.toContainText('River walks'); await page.locator('.settings-close').click();
  expect(errors).toEqual([]);
});
