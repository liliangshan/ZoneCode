import { expect, test, type Page } from '@playwright/test';

const secret = 'fixture-password';
const mysql = JSON.stringify({ command: 'npx', args: ['-y', '@liangshanli/mcp-server-mysql'], env: { MYSQL_HOST: 'db', MYSQL_USER: 'app', MYSQL_PASSWORD: secret } }, null, 2);

/** Bind the real desktop shell and chat frame to an isolated IPC double. No program, file or credential is used. */
async function desktop(page: Page, options: { rows?: boolean; fault?: string; language?: string; unreadable?: boolean } = {}) {
  const errors: string[] = [];
  page.on('pageerror', e => errors.push(e.message));
  await page.addInitScript(({ mysql, options }) => {
    if (window !== top) return;
    const projectId = crypto.randomUUID(), otherId = crypto.randomUUID(), providerId = crypto.randomUUID(), revision = crypto.randomUUID();
    const calls: any[] = [], callbacks = new Map<number, (value: any) => void>();
    const states = ['main','parallel'].map((chatArea,i) => ({ projectId, chatArea, generation: i+1, pid: i+701, cwd: '/demo/site', status: 'idle', executionReady: true, queueVersion: 1 }));
    const schema = { type: 'object', required: ['sql'], properties: { sql: { type: 'string' } } };
    const tools = () => [{ name: 'list_tables', description: '列出所有数据表', inputSchema: schema, readOnly: true, enabled: true, common: false, problem: null },
      { name: 'sql_query_' + 'long_'.repeat(12), description: 'Run <img src=x onerror=alert(1)>', inputSchema: schema, readOnly: false, enabled: true, common: false, problem: null },
      { name: 'broken', description: '', inputSchema: null, readOnly: false, enabled: true, common: false, problem: 'The input schema must describe an object.' }];
    const row = (label: string, more = {}) => ({ label, kind: 'npx', preset: null as string | null, enabled: true, ready: true, tools: 3, readAt: 1766430000000, failure: null as any, off: [] as string[], content: mysql, list: tools(), ...more });
    let fault = options.fault, version = 1, id = 0;
    const saved = options.rows ? [row('mysql', { preset: 'mysql' }), row('remote_' + 'x'.repeat(16), { kind: 'http', enabled: false }), row('old', { ready: false, list: null })] : [] as any[];
    const fixture = { calls, saved, unreadable: options.unreadable, files: [] as any[], instances: [] as any[], lost: [] as any[], race: false, next: null as any, hold: false, full: false, release: null as null | (() => void), bump: () => { version++; } };
    const view = () => ({ revision: `r${version}`, rows: saved.map(({ content, list, ...rest }: any) => rest),
      usage: { tools: saved.filter((r: any) => r.enabled && r.ready).length * 3, tokens: 1234, maxTools: fixture.full ? 5 : 100, maxTokens: 20000,
        common: saved.flatMap((r: any) => r.enabled && r.list || []).filter((t: any) => t.common && t.enabled).length } });
    Object.assign(window, { isTauri: true, mcpTest: fixture,
      __TAURI_INTERNALS__: { transformCallback: (done: any) => { callbacks.set(++id, done); return id; }, unregisterCallback: () => {},
        async invoke(command: string, args: any) {
          if (command === 'list_projects') return { setup: { finished: true }, projects: [{ projectId, path: '/demo/site', displayName: '隔离网站', state: 'open', runtimes: states }, { projectId: otherId, path: '/demo/other', displayName: '另一个网站', state: 'open', runtimes: [] }] };
          if (command === 'runtime_states') return states;
          if (command === 'load_preferences') return options.language ? { theme: 'system', language: options.language, size: 'normal', uiFont: 'system', chatFont: 'inherit' } : null;
          if (command === 'list_providers') return [{ id: providerId, revision, enabled: true, name: '本机服务', protocol: 'anthropic', models: ['local'], defaultModel: 'local' }];
          if (command === 'load_area') return { ...args, state: 'open', receiptsUnavailable: options.unreadable, messages: [], selection: { normal: null, taskFlow: null, compaction: null },
            policy: { reasoningEffort: 'auto', autoCompact: false, permissionMode: 'acceptEdits' }, draft: { text: '', attachments: [] }, queue: { queueId: args.chatArea, version: 1, paused: null, items: [] } };
          if (!command.startsWith('mcp_')) { if (/submit|execution/.test(command)) calls.push({ command }); return null; }
          if (command === 'mcp_service_status') return structuredClone({ instances: fixture.instances, lost: fixture.lost, receiptsUnavailable: fixture.unreadable });
          calls.push({ command, ...args, progress: undefined });
          if (command === 'mcp_call_check') { fixture.lost = fixture.lost.filter(c => c.id !== args.id); return null; }
          if (command === 'mcp_service_close') {
            const at = fixture.instances.findIndex(i => i.label === args.label && i.area === args.chatArea);
            if (fixture.race) fixture.instances[at].phase = 'busy';
            if (fixture.instances[at]?.phase === 'busy' && !args.force) return false;
            if (at >= 0) fixture.instances.splice(at, 1);
            return true;
          }
          const fail = (code: string, more = {}) => { throw { step: 'check', code, ...more }; };
          if (command === 'mcp_service_cancel') { fixture.next = { step: 'start', code: 'cancelled' }; fixture.release?.(); return null; }
          if (args.projectId !== projectId) fail('unavailable');
          if (command === 'mcp_service_reset') { fault = undefined; return null; }
          if (fault) fail(fault);
          if (command === 'mcp_service_list') return view();
          if (command === 'mcp_service_scan') return {revision:`r${version}`,files:structuredClone(fixture.files)};
          const current = saved.find((r: any) => r.label === args.label);
          if (command === 'mcp_service_detail') return current.list && { protocol: '2025-06-18', server: 'fixture 1', tools: current.list };
          if (command === 'mcp_service_content') return current.content;
          if (command === 'mcp_service_clear_logs') return null;
          if (command === 'mcp_service_copy') {
            callbacks.get(args.progress.id)!({ index: 0, message: 'start' });
            const problem = fixture.next; fixture.next = null;
            if (problem) throw problem;
            return 'r1';
          }
          if (args.revision !== `r${version}`) fail('conflict');
          if (command === 'mcp_service_place') {
            current.off = current.off.filter((a: string) => a !== args.chatArea).concat(args.enabled ? [] : [args.chatArea]);
            return `r${++version}`;
          }
          if (command === 'mcp_service_switch') {
            const listed = args.tool && current.list.find((t: any) => t.name === args.tool);
            if (args.common) {
              if (args.enabled && fixture.saved[0].list.some((t: any) => t.common)) fail('budget');
              listed.common = args.enabled; return `r${++version}`;
            }
            if (args.tool) current.list.find((t: any) => t.name === args.tool).enabled = args.enabled; else current.enabled = args.enabled;
            return `r${++version}`;
          }
          if (command === 'mcp_service_remove') { saved.splice(saved.indexOf(current), 1); return `r${++version}`; }
          if (command !== 'mcp_service_save' && command !== 'mcp_service_retest' && command !== 'mcp_service_import') throw 'unexpected';
          let index = 0;
          const send = (message: string) => callbacks.get(args.progress.id)!({ index: index++, message });
          send('check'); send('start');
          if (fixture.hold) await new Promise<void>(done => { fixture.release = done; });
          const problem = fixture.next; fixture.next = null; fixture.release = null;
          if (problem) { if (command === 'mcp_service_retest' && problem.code !== 'cancelled') current.failure = problem; throw problem; }
          if (command === 'mcp_service_import') {
            const {label,source,stamp}=args.selection;
            if (!fixture.files.some(f => f.source===source && f.stamp===stamp && f.rows.some((r:any)=>r.label===label))) fail('sourceChanged');
            if (saved.some(r=>r.label.toLowerCase()===label.toLowerCase())) fail('duplicate');
            saved.push(row(label));return `r${++version}`;
          }
          const draft = args.draft;
          if (command === 'mcp_service_retest') { current.failure = null; current.ready = true; current.list = tools(); }
          else if (draft.replace) saved.find((r: any) => r.label === draft.label).content = draft.content;
          else saved.push(row(draft.label, { preset: draft.preset, content: draft.content, enabled: true }));
          return `r${++version}`;
        },
      },
    });
  }, { mysql, options });
  await page.emulateMedia({ colorScheme: 'dark' });
  await page.setViewportSize({ width: 1310, height: 860 });
  await page.goto('/'); await page.locator('[data-area=main]').first().click();
  const chat = page.frameLocator('iframe');
  await expect(chat.locator('[data-cli-input]')).toBeVisible();
  const draft = chat.locator('[data-role=composer]'), trigger = chat.locator('[data-role=mcp-tools]');
  const panel = page.locator('.mcp-panel');
  const calls = (name?: string) => page.evaluate(n => (Reflect.get(window, 'mcpTest').calls as any[]).filter(c => !n || c.command === `mcp_service_${n}`), name);
  const set = (values: object) => page.evaluate(v => { Object.assign(Reflect.get(window, 'mcpTest'), v); }, values);
  const button = (name: string) => panel.getByRole('button', { name, exact: true });
  const fits = async () => expect(await panel.evaluate(e => e.scrollWidth - e.clientWidth)).toBeLessThanOrEqual(1);
  const type = async (name: string) => { await panel.locator('.dropdown-trigger').click(); await page.getByRole('option', { name, exact: true }).click(); };
  const paste = async (text: string) => {
    await panel.locator('textarea').evaluate((el: HTMLTextAreaElement, value) => {
      el.focus(); el.select();
      el.dispatchEvent(new ClipboardEvent('paste', { bubbles: true, cancelable: true }));
      document.execCommand('insertText', false, value);
    }, text);
  };
  return { chat, draft, trigger, panel, calls, set, button, fits, type, paste, errors };
}
const content = (page: Page) => page.locator('.mcp-panel textarea');

test('MCP: an empty list opens without starting anything and keeps the chat draft', async ({ page }, info) => {
  const { draft, trigger, panel, calls, button, errors } = await desktop(page);
  await draft.fill('保留输入和选区');
  await draft.evaluate((el: HTMLTextAreaElement) => el.setSelectionRange(1, 4));
  await trigger.click();
  await expect(panel).toContainText('还没有工具'); await expect(panel).toContainText('隔离网站');
  expect(await page.locator('.panel-dialog').evaluate(e => e.getBoundingClientRect().width)).toBe(500);
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('empty.png') });
  await button('添加工具').click(); await page.keyboard.press('Escape');
  await expect(panel).toContainText('还没有工具'); await expect(button('添加工具')).toBeFocused();
  await page.keyboard.press('Escape'); await expect(panel).toHaveCount(0);
  await expect(draft).toHaveValue('保留输入和选区');
  expect(await draft.evaluate((el: HTMLTextAreaElement) => [el.selectionStart, el.selectionEnd])).toEqual([1,4]);
  expect((await calls()).every(c => c.command === 'mcp_service_list')).toBe(true);
  expect(errors).toEqual([]);
});

test('MCP: a template fills its fields, names a missing one, and saves after the test', async ({ page }, info) => {
  const { trigger, panel, calls, set, button, fits, type, errors } = await desktop(page, { rows: true });
  await trigger.click(); await button('添加工具').click();
  expect(await page.locator('.panel-dialog').evaluate(e => e.getBoundingClientRect().width)).toBe(1310 * .8);
  // The title and the buttons stay in view while the fields between them scroll.
  const fixed = async () => {
    const body = panel.locator('.mcp-body'), save = button('保存并测试'), title = page.locator('#panel-title');
    const at = async () => [(await title.boundingBox())!.y, (await save.boundingBox())!.y];
    const before = await at();
    expect(await body.evaluate(e => { e.scrollTop = e.scrollHeight; return e.scrollTop; })).toBeGreaterThan(0);
    expect(await at()).toEqual(before);
    expect(before[0]).toBeGreaterThan(0); expect(before[1]! + 30).toBeLessThan(page.viewportSize()!.height);
    expect(await page.locator('.panel-dialog').evaluate(e => e.scrollHeight - e.clientHeight)).toBeLessThanOrEqual(1);
    await body.evaluate(e => { e.scrollTop = 0; });
  };
  await expect(panel.locator('.mcp-fields')).toContainText('command'); await expect(content(page)).toHaveValue('');
  await page.setViewportSize({ width: 1310, height: 620 }); await type('SSH'); await fixed();
  await page.screenshot({ path: info.outputPath('ssh.png') });
  await page.setViewportSize({ width: 1310, height: 860 }); await type('MySQL');
  // The label is taken in this workspace, so the next free one is suggested.
  await expect(panel.locator('input[name=label]')).toHaveValue('mysql-2');
  expect(JSON.parse(await content(page).inputValue())).toMatchObject({ command: 'npx', args: ['-y', '@liangshanli/mcp-server-mysql'], env: { READONLY: 'false', ALLOW_DROP: 'false' } });
  await expect(panel.locator('.mcp-fields tbody tr')).toHaveCount(10);
  const [left, right] = await panel.locator('.mcp-columns > *').evaluateAll(all => all.map(e => e.getBoundingClientRect()));
  expect(left!.right).toBeLessThan(right!.left);
  await set({ next: { step: 'check', code: 'required', field: 'MYSQL_USER' } });
  await button('保存并测试').click();
  await expect(panel.getByRole('alert')).toHaveText('请填写 MYSQL_USER。');
  await expect(panel.locator('tr[aria-invalid]')).toContainText('MYSQL_USER');
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('template.png') });
  await set({ next: { step: 'test', code: 'connection', detail: 'Tool execution failed.\n<b>ECONNREFUSED</b> [redacted]' } });
  await button('保存并测试').click();
  await expect(panel.getByRole('alert')).toContainText('无法连接目标服务器'); await expect(panel.locator('pre')).toContainText('<b>ECONNREFUSED</b>');
  await page.setViewportSize({ width: 320, height: 740 }); await page.emulateMedia({ colorScheme: 'light' });
  await fits(); await fixed();
  await expect(panel.getByRole('alert')).toHaveCSS('color', 'rgb(191, 51, 46)');
  const stacked = await panel.locator('.mcp-columns > *').evaluateAll(all => all.map(e => e.getBoundingClientRect()));
  expect(stacked[0]!.bottom).toBeLessThanOrEqual(stacked[1]!.top);
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('narrow.png') });
  await button('保存并测试').click();
  await expect(panel.getByRole('status')).toHaveText('已保存 mysql-2，共 3 个工具。'); await expect(panel.locator('[data-launch=mysql-2]')).toBeFocused();
  await fits();
  const saves = await calls('save');
  expect(saves.map(c => [c.draft.label, c.draft.preset, c.draft.replace, c.revision])).toEqual(Array(3).fill(['mysql-2', 'mysql', false, 'r1']));
  expect(errors).toEqual([]);
});

test('MCP: external stdio programs keep their arguments and explain how to fix a missing executable', async ({page})=>{
  const {trigger,panel,button,calls,set,paste,errors,fits}=await desktop(page);
  await trigger.click();await button('添加工具').click();
  await expect(panel.locator('.mcp-fields')).toContainText('uvx');
  await expect(panel.locator('.mcp-fields')).toContainText('stdio');
  const config={command:'uvx',args:['fixture-mcp','--dir','a folder']};
  await paste(JSON.stringify({mcpServers:{example:config}}));
  await set({next:{step:'start',code:'executable'}});
  await button('保存并测试').click();await expect(panel.getByRole('alert')).toContainText('绝对路径');
  expect(JSON.parse((await calls('save'))[0].draft.content)).toEqual(config);
  await page.setViewportSize({width:320,height:740});await fits();
  expect(errors).toEqual([]);
});

test('MCP: pasted client configurations are taken apart and JSON errors are located', async ({ page }) => {
  const { trigger, panel, calls, set, button, paste, errors } = await desktop(page);
  await trigger.click(); await button('添加工具').click();
  const label = panel.locator('input[name=label]');
  for (const [text, name] of [[`{"mysql":${mysql}}`, 'mysql'], [`{"mcpServers":{"db_1":${mysql}}}`, 'db_1'], [`"frag": ${mysql},`, 'frag']] as const) {
    await paste(text);
    await expect(label).toHaveValue(name); expect(JSON.parse(await content(page).inputValue())).toEqual(JSON.parse(mysql));
  }
  await paste(`{"a":${mysql},"b":${mysql}}`);
  await expect(panel.getByRole('alert')).toHaveText('一次只能添加一个工具，请逐个添加。'); await expect(label).toHaveValue('frag');
  await button('保存并测试').click(); expect(await calls('save')).toHaveLength(0);
  // Typing is never rewritten.
  await content(page).fill('{"x": {"command": "npx"}}'); await expect(content(page)).toHaveValue('{"x": {"command": "npx"}}');
  await content(page).fill('{\n  "command": npx\n}');
  await set({ next: { step: 'check', code: 'json', at: [2, 14] } }); await button('保存并测试').click();
  await expect(panel.getByRole('alert')).toHaveText('第 2 行第 14 列格式有误，请检查逗号和引号。');
  expect(await content(page).evaluate((el: HTMLTextAreaElement) => el.value.slice(el.selectionStart, el.selectionEnd))).toBe('  "command": npx');
  await set({ next: { step: 'check', code: 'duplicate' } }); await button('保存并测试').click();
  await expect(panel.locator('label [role=alert]')).toHaveText('当前工作区已有这个标志，请换一个。');
  await expect(label).toHaveAttribute('aria-invalid', 'true');
  expect(errors).toEqual([]);
});

test('MCP: unsaved text is kept until the user decides, on every way out', async ({ page }) => {
  const { trigger, panel, button, type, errors } = await desktop(page);
  await trigger.click(); await button('添加工具').click(); await type('Redis');
  await page.keyboard.press('Escape'); await expect(panel).toContainText('还没有工具');
  await button('添加工具').click(); await type('Redis');
  const edited = (await content(page).inputValue()).replace('127.0.0.1', 'cache.local');
  await content(page).fill(edited);
  const question = panel.getByRole('alertdialog');
  await type('SSH'); await expect(question).toContainText('切换类型会替换当前配置内容。'); await button('继续编辑').click();
  await expect(content(page)).toHaveValue(edited);
  for (const leave of [() => page.keyboard.press('Escape'), () => page.locator('.dialog-top').getByRole('button', { name: '关闭' }).click(),
    () => page.mouse.click(5, 5), () => button('返回工具列表').click(), () => button('取消').click()]) {
    await content(page).focus(); await leave();
    await expect(question).toContainText('有未保存的修改。'); await expect(button('继续编辑')).toBeFocused();
    await button('继续编辑').click(); await expect(content(page)).toHaveValue(edited);
  }
  await type('SSH'); await button('替换内容').click(); await expect(panel.locator('input[name=label]')).toHaveValue('ssh');
  await content(page).fill('{}'); await page.locator('.dialog-top').getByRole('button', { name: '关闭' }).click();
  await button('放弃修改').click(); await expect(panel).toHaveCount(0);
  await trigger.click(); await button('添加工具').click(); await expect(content(page)).toHaveValue('');
  expect(errors).toEqual([]);
});

test('MCP: a running test can be cancelled, and leaving cancels it too', async ({ page }) => {
  const { trigger, panel, calls, set, button, errors } = await desktop(page);
  await trigger.click(); await button('添加工具').click();
  await panel.locator('input[name=label]').fill('db'); await content(page).fill(mysql);
  await set({ hold: true }); await button('保存并测试').click();
  await expect(panel.getByRole('status')).toHaveText('正在启动，首次使用可能需要下载…'); await expect(content(page)).toBeDisabled();
  await button('取消测试').click(); await expect(panel.getByRole('alert')).toHaveText('已取消，未保存。');
  await expect(content(page)).toHaveValue(mysql);
  await button('保存并测试').click(); await expect(button('取消测试')).toBeVisible();
  await page.locator('.dialog-top').getByRole('button', { name: '关闭' }).click();
  await expect(panel.getByRole('alertdialog')).toContainText('离开会取消测试'); await button('离开').click();
  await expect(panel).toHaveCount(0);
  const [saves, cancels] = [await calls('save'), await calls('cancel')];
  expect(cancels.map(c => c.attempt)).toEqual(saves.map(c => c.attempt)); expect(saves).toHaveLength(2);
  await trigger.click(); await expect(panel).toContainText('还没有工具');
  expect(errors).toEqual([]);
});

test('MCP: details, switches, retest, editing with the password, and removal', async ({ page }, info) => {
  const { trigger, panel, calls, set, button, fits, errors } = await desktop(page, { rows: true });
  await trigger.click();
  await expect(panel.locator('[data-launch=mysql]')).toContainText('已启用 · 3 个工具'); await expect(panel.locator('[data-launch=old]')).toContainText('不可用');
  await expect(panel).not.toContainText('暂不可用');
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('list.png') });
  await panel.getByRole('switch', { name: '启用 mysql' }).click(); await expect(panel.locator('[data-launch=mysql]')).toContainText('已停用');
  await panel.locator('[data-launch=mysql]').click();
  await expect(panel).toContainText('MySQL · npx · fixture 1 · 协议 2025-06-18');
  await panel.getByRole('switch', { name: '启用 list_tables' }).click(); await expect(panel.getByRole('switch', { name: '启用 list_tables' })).toHaveAttribute('aria-checked', 'false');
  await expect(panel.getByRole('switch', { name: '启用 broken' })).toBeDisabled();
  await panel.locator('summary').nth(1).click(); await expect(panel.locator('img')).toHaveCount(0); await expect(panel.locator('details[open] pre')).toContainText('"sql"');
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('detail.png') });
  await set({ next: { step: 'start', code: 'source', detail: 'npm error code ENOTFOUND' } }); await button('重新测试').click();
  await expect(panel.getByRole('alert')).toContainText('最近一次测试失败'); await expect(panel.getByRole('alert')).toContainText('NPM_CONFIG_REGISTRY');
  await button('重新测试').click(); await expect(panel.getByRole('alert')).toHaveCount(0);
  await button('清除日志').click(); await expect(panel.getByRole('status')).toHaveText('已清除日志。');
  await expect(panel).not.toContainText(secret); expect(await calls('content')).toHaveLength(0);

  await button('编辑').click(); await expect(content(page)).toHaveValue(mysql);
  await expect(panel.locator('input[name=label]')).toBeDisabled(); await expect(panel.locator('.dropdown-trigger')).toBeDisabled();
  await content(page).fill(mysql.replace('"db"', '"db2"'));
  // Another window saved in the meantime.
  await page.evaluate(() => Reflect.get(window, 'mcpTest').bump()); await button('保存并测试').click();
  await expect(panel.getByRole('alert')).toContainText('工具配置已在别处修改');
  await button('取消').click(); await button('放弃修改').click(); await expect(button('编辑')).toBeVisible();
  await expect(page.locator('body')).not.toContainText(secret); await expect(content(page)).toHaveCount(0);
  await page.setViewportSize({ width: 320, height: 740 }); await fits();
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('detail-narrow.png') });
  await button('返回工具列表').click(); await fits(); await panel.locator('[data-launch=old]').click();
  await expect(panel).toContainText('工具列表已失效，请重新测试。');
  await button('删除').click(); await expect(panel.getByRole('alertdialog')).toContainText('确认删除 old');
  await expect(button('取消')).toBeFocused(); expect(await calls('remove')).toHaveLength(0);
  await panel.getByRole('alertdialog').getByRole('button', { name: '删除' }).click();
  await expect(panel.locator('.mcp-row')).toHaveCount(2);
  expect(errors).toEqual([]);
});

test('MCP: an unreadable configuration is replaced only after confirmation, and settings share the panel', async ({ page }, info) => {
  const { panel, calls, button, errors } = await desktop(page, { fault: 'foreign' });
  await page.locator('.gear-anchor > button').click(); await page.locator('[data-menu=settings]').click();
  await page.locator('[data-category=mcp]').click();
  await expect(panel.getByRole('alert')).toContainText('无法解密'); await expect(button('添加工具')).toHaveCount(0);
  await button('清除并重新添加').click(); await expect(panel.getByRole('alertdialog')).toContainText('会改名保留'); expect(await calls('reset')).toHaveLength(0);
  await panel.getByRole('alertdialog').getByRole('button', { name: '清除并重新添加' }).click();
  await button('添加工具').click(); await content(page).fill('{}');
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('settings.png') });
  await expect(button('保存并测试')).toBeInViewport({ ratio: 1 });
  await page.locator('[data-category=about]').click(); await expect(panel.getByRole('alertdialog')).toContainText('有未保存的修改。');
  await button('继续编辑').click(); await page.locator('.settings-close').click();
  await button('放弃修改').click(); await expect(page.locator('.settings-dialog')).toHaveCount(0);
  expect(errors).toEqual([]);
});

test('MCP: above the limit everything stays enabled and common tools are marked one by one', async ({ page }, info) => {
  const { trigger, panel, calls, set, button, fits, errors } = await desktop(page, { rows: true });
  await trigger.click(); await expect(panel).toContainText('已启用 3 个工具，每次请求约占 1,234 Token（上限 20,000）。');
  await set({ full: true });
  await panel.getByRole('switch', { name: /启用 remote/ }).click();
  const note = (common: number) => `已启用 6 个工具，超出每次请求的上限。只有标为常用的 ${common} 个直接提供，其余由模型按需检索。`;
  await expect(panel).toContainText(note(0)); await expect(panel.getByRole('status')).toHaveCount(0);
  await panel.locator('[data-launch=mysql]').click();
  const mark = panel.getByRole('button', { name: '将 list_tables 标为常用' });
  await expect(mark).toHaveAttribute('aria-pressed', 'false'); await mark.click();
  await expect(mark).toHaveAttribute('aria-pressed', 'true');
  // A broken tool cannot be marked, and one too many is refused with the reason.
  await expect(panel.getByRole('button', { name: '将 broken 标为常用' })).toBeDisabled();
  await panel.getByRole('button', { name: /将 sql_query/ }).click();
  await expect(panel.getByRole('alert')).toHaveText('常用工具已到上限（最多 5 个工具，约 20,000 Token）。请先取消其他常用工具。');
  await page.screenshot({ path: info.outputPath('common.png') });
  // A tool that is switched off can only lose its mark.
  await panel.getByRole('switch', { name: '启用 list_tables' }).click(); await expect(mark).toBeEnabled();
  expect((await calls('switch')).map(c => [c.tool, c.enabled, c.common])).toEqual([[null, true, undefined], ['list_tables', true, true],
    [expect.stringContaining('sql_query'), true, true], ['list_tables', false, undefined]]);
  await page.setViewportSize({ width: 320, height: 740 }); await page.emulateMedia({ colorScheme: 'light' }); await fits();
  await page.screenshot({ path: info.outputPath('common-narrow.png') });
  await button('返回工具列表').click(); await expect(panel).toContainText(note(0)); await fits();
  expect(errors).toEqual([]);
});

for (const language of ['en', 'zh-tw', 'ja', 'ko', 'fr', 'de']) test(`MCP: ${language} fits the editor at both widths`, async ({ page }, info) => {
  const { trigger, panel, fits, errors } = await desktop(page, { rows: true, language });
  await trigger.click(); await panel.locator('[data-launch=add]').click();
  await panel.locator('.dropdown-trigger').click(); await page.getByRole('option', { name: 'SQL Server' }).click();
  await fits();
  // Seven languages: no source text may be left in the interface around the user's own data.
  if (language !== 'zh-tw' && language !== 'ja') expect(await panel.innerText()).not.toMatch(/\p{Script=Han}/u);
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath(`${language}.png`) });
  await page.setViewportSize({ width: 320, height: 740 }); await fits();
  for (const actions of await panel.locator('.settings-actions').all()) expect(await actions.evaluate(e => e.scrollWidth - e.clientWidth)).toBeLessThanOrEqual(1);
  expect(errors).toEqual([]);
});

const instance = (label: string, area: string, more = {}) => ({ label, area, phase: 'idle', idle: 0, local: true, memory: 190 * 1048576, ...more });

test('MCP: the list shows what is running and asks before a call is cut off', async ({ page }, info) => {
  const { trigger, panel, calls, set, fits, errors } = await desktop(page, { rows: true });
  await trigger.click();
  await expect(panel.locator('.mcp-row')).toHaveCount(3); await expect(panel.locator('.mcp-instances')).toHaveCount(0);
  const remote = 'remote_' + 'x'.repeat(16);
  await set({ instances: [instance('mysql', 'main', { phase: 'busy', idle: null }), instance('mysql', 'parallel', { idle: 754 }), instance(remote, 'main', { local: false, memory: null, idle: 59 })] });
  const lines = panel.locator('.mcp-instances li');
  await expect(lines).toHaveCount(3);
  await expect(lines.locator('.mcp-state')).toHaveText(['主工作区 · 正在执行 · 190 MB', '并行任务区 · 空闲 12 分钟 · 190 MB', '主工作区 · 空闲不到 1 分钟']);
  await page.screenshot({ path: info.outputPath('running.png') });

  // Idle: closed at once. Busy: nothing happens before the answer, and Cancel is the default.
  await panel.getByRole('button', { name: '关闭 mysql · 并行任务区' }).click();
  await expect(lines).toHaveCount(2);
  await panel.getByRole('button', { name: '关闭 mysql · 主工作区' }).click();
  const question = panel.getByRole('alertdialog');
  await expect(question).toContainText('可能已经生效，但无法确认结果');
  await expect(question.getByRole('button', { name: '取消' })).toBeFocused();
  await page.screenshot({ path: info.outputPath('confirm.png') });
  await question.getByRole('button', { name: '取消' }).click();
  await expect(question).toHaveCount(0); await expect(lines).toHaveCount(2);
  expect((await calls('close')).map(c => [c.label, c.chatArea, c.force])).toEqual([['mysql', 'parallel', false]]);
  await panel.getByRole('button', { name: '关闭 mysql · 主工作区' }).click();
  await question.getByRole('button', { name: '仍要关闭' }).click();
  await expect(lines).toHaveCount(1);
  expect((await calls('close')).at(-1)).toMatchObject({ label: 'mysql', chatArea: 'main', force: true });

  // It looked idle, but a call had just begun: the native side refuses and the question appears.
  await set({ race: true });
  await panel.getByRole('button', { name: `关闭 ${remote} · 主工作区` }).click();
  await expect(question).toBeVisible(); await expect(lines).toHaveCount(1);
  // The call ends while the question is open, so there is nothing left to ask.
  await set({ race: false, instances: [instance('old', 'main', { phase: 'waiting', idle: null, memory: null }), instance('old', 'parallel', { phase: 'starting', idle: null, memory: null }), instance('mysql', 'main', { memory: null })] });
  await expect(question).toHaveCount(0);
  await expect(lines.locator('.mcp-state')).toHaveText(['主工作区 · 空闲不到 1 分钟 · 内存未知', '主工作区 · 等待可用名额', '并行任务区 · 正在启动']);
  await fits(); expect(errors).toEqual([]);
});

for (const language of ['zh-cn', 'zh-tw', 'en', 'ja', 'ko', 'fr', 'de']) test(`MCP: running services in ${language} fit a narrow window`, async ({ page }, info) => {
  const { trigger, panel, set, fits, errors } = await desktop(page, { rows: true, language });
  await trigger.click();
  await set({ instances: [instance('mysql', 'main', { phase: 'busy', idle: null }), instance('mysql', 'parallel', { idle: 1799 })] });
  await expect(panel.locator('.mcp-instances li')).toHaveCount(2);
  await panel.locator('.mcp-close').first().click();
  await expect(panel.getByRole('alertdialog')).toBeVisible();
  if (!language.startsWith('zh')) expect(await panel.locator('.mcp-instances').innerText()).not.toMatch(/空闲|正在执行|关闭|工作区/);
  await page.setViewportSize({ width: 320, height: 740 }); await page.emulateMedia({ colorScheme: 'light' });
  await fits();
  expect(await panel.locator('.mcp-instances li').evaluateAll(all => all.every(e => e.scrollWidth <= e.clientWidth + 1))).toBe(true);
  await panel.getByRole('alertdialog').scrollIntoViewIfNeeded();
  await page.screenshot({ path: info.outputPath('narrow.png') });
  expect(errors).toEqual([]);
});

for (const fault of ['damaged','newer']) test(`F07: HTTP review survives ${fault} catalog`,async({page},info)=>{
  const {trigger,panel,calls,set,fits,errors}=await desktop(page,{fault});
  await set({lost:[{id:'project-http:review',service:'ZoneCode',tool:'http_fetch',credential:{area:'main',execution:'12345678',stage:'unknown'}}]});
  await trigger.click();await expect(panel.locator('.mcp-trouble')).toBeVisible();
  const review=panel.locator('.mcp-lost');await expect(review).toContainText('结果未知');
  await page.setViewportSize({width:320,height:820});await fits();
  await review.locator('button').first().hover();await page.screenshot({path:info.outputPath('independent.png')});
  await review.locator('button').first().press('Enter');await expect(review).toHaveCount(0);
  const writes=(await calls()).filter(c=>c.command!=='mcp_service_list');
  expect(writes.map(c=>[c.command,c.id,c.applied])).toEqual([['mcp_call_check','project-http:review',true]]);
  await expect(panel.locator('.mcp-trouble')).toBeVisible();expect(errors).toEqual([]);
});

for (const language of ['zh-cn','de']) test(`F08: unreadable project receipts are not an empty list, ${language}`, async ({page}, info) => {
  const {trigger,panel,set,calls,fits,errors} = await desktop(page, {language, unreadable:true});
  await expect(trigger).toHaveAttribute('data-lost','!');
  await set({lost:[{ id:'other', service:'mysql', tool:'list_tables', at:1766430000 }]});
  await trigger.click();
  const alert = panel.getByRole('alert'), retry = panel.locator('.mcp-trouble button');
  await expect(alert).toContainText(language === 'de' ? 'nicht lesbar' : '不要重复发送请求');
  await expect(panel.locator('.mcp-lost')).toContainText('mysql');
  await retry.hover(); await retry.focus(); await expect(retry).toBeFocused(); await fits();
  await page.screenshot({path:info.outputPath('read-error.png')});
  await page.emulateMedia({colorScheme:'light'}); await page.setViewportSize({width:320,height:820});
  await panel.evaluate(e => {e.style.fontSize='20px';}); await fits();
  await page.screenshot({path:info.outputPath('retry.png')});
  await set({unreadable:false}); await retry.press('Enter');
  await expect(alert).toHaveCount(0); await expect(trigger).toHaveAttribute('data-lost','1');
  expect((await calls()).filter(c => c.command !== 'mcp_service_list')).toEqual([]);
  expect(errors).toEqual([]);
});

test('MCP: lost calls are listed until the user says what happened', async ({ page }, info) => {
  const { chat, trigger, panel, calls, set, fits, errors } = await desktop(page);
  const long = 'execute_' + 'statement_'.repeat(5);
  await set({ lost: [{ id: 'b', service: 'mysql', tool: long, at: 1766430000 }, { id: 'a', service: 'ssh', tool: 'exec', at: 1766420000 }] });
  await trigger.click();
  const box = panel.getByRole('region', { name: '待核对的调用' });
  await expect(box.locator('li')).toHaveCount(2); await expect(box).toContainText('2 次调用已发出');
  // Shown although no tool is saved any more.
  await expect(panel).toContainText('还没有工具');
  await expect(trigger).toHaveAttribute('data-lost', '2');
  await page.screenshot({ path: info.outputPath('lost.png') });
  await box.getByRole('button', { name: '已生效 ssh · exec' }).click(); await expect(box.locator('li')).toHaveCount(1);
  await expect(trigger).toHaveAttribute('data-lost', '1');
  await page.setViewportSize({ width: 320, height: 740 }); await page.emulateMedia({ colorScheme: 'light' }); await fits();
  await page.screenshot({ path: info.outputPath('lost-narrow.png') });
  await box.getByRole('button', { name: `未生效 mysql · ${long}` }).click(); await expect(box).toHaveCount(0);
  await expect(chat.locator('[data-role=mcp-tools][data-lost]')).toHaveCount(0);
  expect((await calls()).filter(c => c.command === 'mcp_call_check').map(c => [c.id, c.applied])).toEqual([['a', true], ['b', false]]);
  expect(errors).toEqual([]);
});

for (const language of ['zh-cn','de']) test(`MCP: private HTTP review never issues another call, ${language}`, async ({page},info)=>{
  const {trigger,panel,calls,set,fits,errors}=await desktop(page,{language});
  const lost=['unknown','undelivered','withheld'].map((stage,index)=>({id:`project-http:${index}`,service:'ZoneCode',tool:'http_fetch',
    credential:{area:index===1?'parallel':'main',execution:`${index}abc1234-0000-4000-8000-000000000000`,stage}}));
  await set({lost}); await trigger.click();
  const box=panel.locator('.mcp-lost'); await expect(box.locator('li')).toHaveCount(3);
  await expect(box).not.toContainText(/1970|project-http:/);
  if (language==='zh-cn') for (const text of ['结果未知，先核对','已收到响应，结果未送达','已收到响应，内容已隐藏','确认不会重新发送请求','并行任务区']) await expect(box).toContainText(text);
  for (const [width,colorScheme] of [[1120,'dark'],[320,'light']] as const) {
    await page.setViewportSize({width,height:800}); await page.emulateMedia({colorScheme}); await fits();
    await box.locator('button').first().hover();
    expect(await box.locator('li').evaluateAll(rows=>rows.every(el=>el.scrollWidth<=el.clientWidth+1))).toBe(true);
    await page.screenshot({path:info.outputPath(`private-${language}-${width}.png`)});
  }
  for (const [n,which] of [0,1,0].entries()) {
    const button=box.locator('li').first().locator('button').nth(which);
    await button.focus(); await button.press('Enter'); await expect(box.locator('li')).toHaveCount(2-n);
  }
  await expect(box).toHaveCount(0);
  const sent=await calls();
  expect(sent.filter(c=>c.command==='mcp_call_check').map(c=>[c.id,c.applied])).toEqual(lost.map((c,i)=>[c.id,i!==1]));
  expect(sent.some(c=>/submit|execution/.test(c.command))).toBe(false); expect(errors).toEqual([]);
});

test('MCP: a service can be limited to one area and copied to another workspace', async ({ page }, info) => {
  const { trigger, panel, calls, set, button, fits, errors } = await desktop(page, { rows: true });
  await trigger.click(); await panel.locator('[data-launch=mysql]').click();
  const parallel = panel.getByRole('checkbox', { name: '并行任务区' });
  await expect(parallel).toBeChecked(); await parallel.click(); await expect(parallel).not.toBeChecked();
  await expect(panel.getByRole('checkbox', { name: '主工作区' })).toBeChecked();
  expect((await calls('place')).map(c => [c.label, c.chatArea, c.enabled])).toEqual([['mysql', 'parallel', false]]);
  await button('复制到其他工作区').click();
  await expect(panel).toContainText('会带上密码'); await expect(panel.locator('.dropdown-trigger')).toContainText('另一个网站');
  await page.screenshot({ path: info.outputPath('copy.png') });
  await set({ next: { step: 'check', code: 'duplicate' } });
  await button('复制并测试').click(); await expect(panel.getByRole('alert')).toContainText('已有这个标志');
  await button('复制并测试').click(); await expect(panel.getByRole('status')).toHaveText('已复制到 另一个网站。');
  expect(await calls('copy')).toHaveLength(2);
  await page.setViewportSize({ width: 320, height: 740 }); await button('复制到其他工作区').click(); await fits();
  await page.screenshot({ path: info.outputPath('copy-narrow.png') });
  expect(errors).toEqual([]);
});

type ImportFile = { source: string; stamp: string; error: string | null;
  rows: {label: string; kind: string; preset?: string; failure?: {code:string}}[] };
const sources = (): ImportFile[] => [
  {source:'.vscode/mcp.json',stamp:'v1',error:null,rows:[
    {label:'docs',kind:'node'}, {label:'query',kind:'http'}, {label:'mysql',kind:'npx',preset:'mysql',failure:{code:'duplicate'}},
  ]},
  {source:'.cursor/mcp.json',stamp:'c1',error:null,rows:[{label:'QUERY',kind:'node'}, {label:'cache',kind:'npx',preset:'redis'}]},
  {source:'.mcp.json',stamp:'r1',error:null,rows:[{label:'local',kind:'stdio'}, {label:'blocked',kind:'unknown',failure:{code:'command'}}]},
];

test('MCP import: only one tab can contribute to a batch, including same names in different files', async ({page},info)=>{
  const {trigger,panel,draft,button,set,calls,fits,errors}=await desktop(page,{rows:true});
  await draft.fill('保留我的草稿');await trigger.click();await button('导入').hover();
  expect(await calls('scan')).toHaveLength(0);await set({files:sources()});await button('导入').click();
  const row=(label:string)=>panel.getByRole('checkbox').filter({has:page.locator('b',{hasText:new RegExp('^'+label+'$')})});
  const tab=(name:string)=>panel.getByRole('tab',{name,exact:true});
  const selected=panel.getByRole('checkbox',{checked:true});
  await expect(panel.getByRole('tab')).toHaveText(['VS Code','Cursor','.mcp.json']);
  await expect(tab('VS Code')).toHaveAttribute('aria-selected','true');
  await expect(panel.getByRole('tabpanel')).toHaveAccessibleName('VS Code');
  await expect(panel.getByRole('checkbox')).toHaveCount(3);expect(await calls('scan')).toHaveLength(1);
  await expect(button('导入并测试')).toBeDisabled();await expect(row('mysql')).toBeDisabled();await expect(row('blocked')).toHaveCount(0);
  await expect(panel).not.toContainText(secret);await expect(row('mysql')).toContainText('当前工作区已存在');
  await button('全选结果').click();await expect(selected).toHaveCount(2);await expect(row('query')).toBeChecked();
  await button('取消全选').click();await expect(selected).toHaveCount(0);
  const search=panel.getByRole('searchbox');await search.fill('docs');await button('全选结果').click();
  await search.fill('cache');await expect(panel).toContainText('没有匹配的工具');
  await tab('Cursor').hover();await tab('Cursor').click();await expect(search).toHaveValue('');
  await expect(selected).toHaveCount(0);await expect(button('导入并测试')).toBeDisabled();
  await expect(panel).toContainText('.cursor/mcp.json');await expect(row('docs')).toHaveCount(0);
  await row('QUERY').press('Space');await tab('Cursor').press('ArrowRight');
  await expect(tab('.mcp.json')).toBeFocused();await expect(row('blocked')).toBeDisabled();
  await expect(row('local')).toContainText('stdio');
  await expect(selected).toHaveCount(0);await row('local').click();await tab('.mcp.json').press('Home');
  await expect(tab('VS Code')).toBeFocused();await expect(selected).toHaveCount(0);
  await button('全选结果').click();await row('docs').hover();await fits();
  expect(await calls('import')).toHaveLength(0);await page.screenshot({path:info.outputPath('mcp-source-tabs.png')});
  await button('导入并测试').click();await expect(panel.getByRole('status')).toHaveText('已导入 2 个，未导入 0 个。');
  const imported=await calls('import');expect(imported.map(c=>[c.selection.source,c.selection.stamp,c.selection.label,c.revision])).toEqual([
    ['.vscode/mcp.json','v1','docs','r1'],['.vscode/mcp.json','v1','query','r2']]);
  expect(new Set(imported.map(c=>c.attempt)).size).toBe(2);
  for(const call of imported){expect(Object.keys(call.selection).sort()).toEqual(['label','source','stamp']);expect(call.draft).toBeUndefined();}
  await tab('Cursor').click();await expect(panel.getByRole('status')).toHaveCount(0);
  await expect(row('QUERY')).toBeDisabled();await expect(row('QUERY')).toContainText('当前工作区已存在');
  await button('全选结果').click();await expect(selected).toHaveCount(1);await button('导入并测试').click();
  await expect(panel.getByRole('status')).toHaveText('已导入 1 个，未导入 0 个。');
  expect((await calls('import'))[2]).toMatchObject({revision:'r3',selection:{source:'.cursor/mcp.json',label:'cache',stamp:'c1'}});
  await tab('VS Code').click();await expect(row('query')).toBeDisabled();
  await expect(panel.getByRole('status')).toHaveText('已导入 2 个，未导入 0 个。');
  await button('返回工具列表').click();await expect(panel.locator('.mcp-row')).toHaveCount(6);await expect(button('导入')).toBeFocused();
  await page.keyboard.press('Escape');await expect(draft).toHaveValue('保留我的草稿');expect(errors).toEqual([]);
});

test('MCP import: source errors, partial success, retry and rescan remain scoped',async({page},info)=>{
  const {trigger,panel,button,set,calls,errors}=await desktop(page);
  await trigger.click();await button('导入').click();await expect(panel).toContainText('未找到项目 MCP 配置');
  await expect(panel.getByRole('tab')).toHaveCount(0);
  const files=sources();files[0]={source:'.vscode/mcp.json',stamp:'broken',error:'json',rows:[]};
  await set({files,next:{code:'connection',detail:'fixture-password'}});await button('重新扫描').click();
  const cursor=panel.getByRole('tab',{name:'Cursor'}),root=panel.getByRole('tab',{name:'.mcp.json',exact:true});
  await expect(cursor).toHaveAttribute('aria-selected','true');await expect(panel.getByRole('alert')).toHaveCount(0);
  await panel.getByRole('tab',{name:'VS Code'}).click();await expect(panel.getByRole('alert')).toContainText('配置文件格式有误');
  await expect(button('导入并测试')).toBeDisabled();await cursor.click();await button('全选结果').click();
  await button('导入并测试').click();await expect(panel.getByRole('status')).toHaveText('已导入 1 个，未导入 1 个。');
  await expect(panel).toContainText('无法连接目标服务器');await expect(panel).not.toContainText(secret);
  await expect(panel.getByRole('checkbox',{checked:true})).toHaveCount(1);await button('导入并测试').click();
  await expect(panel.getByRole('status')).toHaveText('已导入 2 个，未导入 0 个。');
  expect((await calls('import')).map(c=>c.revision)).toEqual(['r1','r1','r2']);
  await root.click();await button('全选结果').click();await set({next:{code:'sourceChanged'}});await button('导入并测试').click();
  await expect(panel.getByRole('alert')).toContainText('来源文件已变化');await expect(button('导入并测试')).toBeDisabled();
  await cursor.click();await expect(panel.getByRole('alert')).toHaveCount(0);await cursor.press('End');
  await expect(panel.getByRole('alert')).toContainText('来源文件已变化');expect(await calls('import')).toHaveLength(4);
  await page.screenshot({path:info.outputPath('mcp-import-conflict.png')});
  await button('重新扫描').click();await expect(root).toHaveAttribute('aria-selected','true');
  await expect(panel.getByRole('checkbox',{checked:true})).toHaveCount(0);
  await set({files:[sources()[0]]});await button('重新扫描').click();await expect(panel.getByRole('tab')).toHaveCount(1);
  await expect(panel.getByRole('tabpanel')).toHaveAccessibleName('VS Code');expect(errors).toEqual([]);
});

test('MCP import: settings shares the picker; cancellation stops pending rows',async({page})=>{
  const {panel,button,set,calls,errors}=await desktop(page,{rows:true});
  await page.locator('.gear-anchor > button').click();await page.locator('[data-menu=settings]').click();await page.locator('[data-category=mcp]').click();
  await set({files:sources(),hold:true});await button('导入').click();await button('全选结果').click();await button('导入并测试').click();
  await expect(panel.getByRole('status')).toContainText('正在启动');
  await expect(panel.getByRole('tab',{name:'Cursor'})).toBeDisabled();await button('取消导入').click();
  await expect(panel.getByRole('tab',{name:'Cursor'})).toBeEnabled();
  await expect(panel).toContainText('已取消，未保存');expect(await calls('import')).toHaveLength(1);expect(await calls('cancel')).toHaveLength(1);
  await button('导入并测试').click();await expect(panel.getByRole('status')).toContainText('正在启动');
  await page.locator('[data-category=about]').click();await expect(panel.getByRole('alertdialog')).toBeVisible();await button('离开').click();
  await expect(panel).toHaveCount(0);expect(await calls('import')).toHaveLength(2);expect(errors).toEqual([]);
});

for (const language of ['zh-cn','zh-tw','en','de','fr','ko','ja']) test(`MCP import: narrow picker and long labels in ${language}`,async({page},info)=>{
  const {trigger,panel,set,fits,errors}=await desktop(page,{rows:true,language});
  const files=sources();files[0]!.rows.push({label:'name'.repeat(60),kind:'unknown',failure:{code:'label'}});
  await set({files});await page.setViewportSize({width:320,height:675});await page.emulateMedia({colorScheme:'light'});
  await trigger.click();await fits();await panel.locator('[data-launch="project:import"]').click();
  const tabs=panel.getByRole('tab');await expect(tabs).toHaveCount(3);await tabs.nth(1).click();await tabs.first().click();
  await expect(panel.getByRole('tablist')).toBeInViewport({ratio:1});
  const rows=panel.getByRole('checkbox');await expect(rows).toHaveCount(4);await rows.first().click();await rows.nth(3).scrollIntoViewIfNeeded();await fits();
  await expect(panel.locator('.filled')).toBeInViewport({ratio:1});
  expect(await panel.locator('.model-options').evaluate(e=>e.scrollWidth-e.clientWidth)).toBeLessThanOrEqual(1);
  if(language==='de'||language==='zh-cn')await page.screenshot({path:info.outputPath('mcp-import-narrow.png')});
  expect(errors).toEqual([]);
});
