import { expect, test, type Page } from '@playwright/test';

/** Mount the desktop project shell against an isolated IPC double. Native tests check actual disk state. */
async function open(page: Page, beforeFill?: () => Promise<void>) {
  const errors: string[] = [];
  page.on('pageerror', e => errors.push(e.message));
  await page.addInitScript(() => {
    if (window !== top) return;
    const ids = [crypto.randomUUID(), crypto.randomUUID()];
    // Reloading an area returns its original conversation, not a newly created queue.
    const queues = new Map<string, string>();
    const calls: { command: string; args: Record<string,string> }[] = [];
    const details = [
      { path: 'src/index.html', kind: 'modified', before: '<main>\n  <h1>Weekend walks</h1>\n</main>', after: '<main>\n  <h1>River walks</h1>\n</main>' },
      { path: 'src/guide.md', kind: 'added', before: null, after: 'Walk by the river.' },
      { path: 'src/old.txt', kind: 'deleted', before: 'Old path', after: null },
      { path: 'assets/' + 'long-unbroken-name-'.repeat(7) + '.txt', kind: 'modified', before: 'Old', after: 'New' },
    ].map((row, i) => ({ ...row, id: crypto.randomUUID(), chatArea: i === 2 ? null : i % 2 ? 'parallel' : 'main', canUndo: i < 2, undone: false }));
    let release: () => void = () => {};
    Object.assign(window, { isTauri: true, inspectorTest: { calls, release: () => release() }, __TAURI_INTERNALS__: {
      transformCallback: () => 1, unregisterCallback: () => {},
      /** Record exact requests. No real user paths, files or keys are read. */
      async invoke(command: string, args: Record<string,string>) {
        if (command === 'list_projects') return ids.map((projectId, i) => ({ projectId, displayName: i ? '第二个站点' : '河畔网站', path: `/fixture/${i}/site`, state: 'open' }));
        if (command === 'load_preferences') return null;
        if (command === 'list_providers' || command === 'runtime_states') return [];
        if (command === 'load_area') {
          const key = `${args.projectId}:${args.chatArea}`;
          if (!queues.has(key)) queues.set(key, crypto.randomUUID());
          return { ...args, state: 'open', messages: [], draft: { text: '', attachments: [] }, queue: { queueId: queues.get(key), version: 1, paused: null, items: [] } };
        }
        calls.push({ command, args });
        if (args.projectId !== ids[0]) {
          if (args.projectId === ids[1] && command === 'list_files') return [{ name: 'other.md', directory: false }];
          if (args.projectId === ids[1] && command === 'file_changes') return [];
          throw 'unavailable';
        }
        if (command === 'list_files') return args.path === '' ? [{ name: 'src', directory: true }, { name: 'readme.md', directory: false }] :
          ['index.html', 'photo.bin', 'slow.md', 'long-unbroken-name-'.repeat(7) + '.ts'].map(name => ({ name, directory: false }));
        if (command === 'read_file') {
          if (args.path === 'src/photo.bin') throw 'text';
          if (args.path === 'src/slow.md') { await new Promise<void>(resolve => { release = resolve; }); return 'late result'; }
          return '<script>throw new Error("literal")</script>\n<h1>River walks</h1>';
        }
        if (command === 'file_changes') return details.map(({ id, path, kind, chatArea, undone }) => ({ id, path, kind, chatArea, undone }));
        const row = details.find(item => item.id === args.changeId);
        if (command === 'file_change' && row) return structuredClone(row);
        if (command === 'undo_change' && row?.canUndo) {
          row.canUndo = false;
          if (row.kind === 'added') throw 'conflict';
          row.undone = true; return;
        }
        throw 'unavailable';
      },
    } });
  });
  await page.setViewportSize({ width: 1320, height: 850 }); await page.goto('/');
  await page.locator('[data-area=main]').first().click();
  const tools = page.locator('.inspector');
  const button = (name: string) => tools.getByRole('button', { name, exact: true });
  const row = (name: string) => tools.getByRole('treeitem', { name, exact: true });
  const tab = (name: string) => tools.getByRole('tab', { name, exact: true });
  const calls = () => page.evaluate(() => Reflect.get(window, 'inspectorTest').calls as { command: string; args: Record<string,string> }[]);
  await beforeFill?.();
  const draft = page.frameLocator('iframe').locator('[data-role=composer]'); await draft.fill('保留这份草稿');
  return { tools, button, row, tab, calls, errors, draft };
}

test('Files: only changes and refresh remain in the directory toolbar', async ({page}, info) => {
  const { tools, button, row, calls, errors, draft } = await open(page);
  const bar = tools.locator('.dock-quick-tools');
  await expect(row('src')).toBeVisible();
  for (const width of [1320, 320]) {
    await page.emulateMedia({ colorScheme: width === 320 ? 'light' : 'dark' });
    await page.setViewportSize({ width, height: 790 });
    if (width === 320) await page.getByRole('button', { name: '展开右栏' }).click();
    await expect(bar.getByRole('button')).toHaveCount(2);
    await expect(tools.getByRole('button', { name: /^浏览器(预览)?$/ })).toHaveCount(0);
    const changes = button('本次修改'), refresh = button('刷新');
    await changes.hover(); await expect(refresh).toBeVisible();
    expect(await bar.evaluate(el => el.scrollWidth - el.clientWidth)).toBeLessThanOrEqual(1);
    const [left, right] = await Promise.all([changes.boundingBox(), refresh.boundingBox()]);
    expect(Math.abs((left!.y + left!.height / 2) - (right!.y + right!.height / 2))).toBeLessThanOrEqual(1);
    expect(left!.x + left!.width).toBeLessThan(right!.x);
    await tools.screenshot({path:info.outputPath(`files-${width}.png`)});
    await changes.press('Enter'); await expect(tools.locator('.change-row')).toHaveCount(4);
    await changes.click(); await expect(tools.locator('#tool-changes')).toBeHidden();
    const reads = async () => (await calls()).filter(c => c.command === 'list_files').length;
    const before = await reads(); await refresh.click(); await expect.poll(reads).toBeGreaterThan(before);
    await expect(row('src')).toBeVisible();
  }
  expect((await calls()).some(c => /^(browser_|preview_)/.test(c.command))).toBe(false);
  await expect(draft).toHaveValue('保留这份草稿'); expect(errors).toEqual([]);
});

test('Files: pinned tree loads immediately, read-only text, rejected binary, navigation and late reply', async ({ page }, info) => {
  const { tools, button, row, tab, calls, errors, draft } = await open(page);
  await expect(tab('文件目录')).toHaveAttribute('aria-selected', 'true');
  await expect(row('src')).toBeVisible();
  expect((await calls()).map(c => [c.command, c.args.path])).toEqual([['list_files','']]);
  await row('src').hover(); await row('src').click(); await row('index.html').click();
  // The file has its own tab, and the folder stays open behind it.
  await expect(tab('index.html')).toHaveAttribute('aria-selected', 'true');
  const view = tools.locator('.source-view:visible'), pre = view.locator('.source-text pre').last(); await expect(pre).toContainText('<script>');
  await expect(tools.locator('.source-view :is(script, textarea, input, [contenteditable])')).toHaveCount(0);
  // This double has no native view, so the page falls back to its source.
  expect((await calls()).filter(c => c.command !== 'preview_action').map(c => c.args.path)).toEqual(['', 'src', 'src/index.html']);
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('files.png') });
  await tab('文件目录').click(); await expect(row('index.html')).toHaveAttribute('aria-selected', 'true');
  await row('photo.bin').click(); await expect(view.getByRole('alert')).toContainText('100 MiB');
  await tab('文件目录').click(); await row('slow.md').click();
  await expect(view.getByRole('status')).toHaveText('正在读取…');
  await page.locator('[data-area=main]').nth(1).click(); await expect(tools.getByRole('tab')).toHaveText(['文件目录']);
  await expect(row('other.md')).toBeVisible();
  await page.evaluate(() => Reflect.get(window, 'inspectorTest').release()); await expect(tools).not.toContainText('late result');
  await button('本次修改').click(); await expect(tools).toContainText('暂无修改记录'); await expect(button('撤销修改')).toHaveCount(0);
  await page.locator('[data-area=main]').first().click(); await expect(draft).toHaveValue('保留这份草稿'); expect(errors).toEqual([]);
});

test('Changes: immutable versions, confirmation and conflict, narrow project drawer', async ({ page }, info) => {
  await page.emulateMedia({ colorScheme: 'dark' });
  const { tools, button, tab, calls, errors, draft } = await open(page);
  const back = () => tab('文件目录').click();
  const undoButton = () => button('撤销修改');
  await button('本次修改').click(); const rows = tools.locator('.change-row'); await expect(rows).toHaveCount(4);
  expect((await calls()).map(c => c.command)).toContain('file_changes');
  await rows.first().hover(); await rows.first().click();
  await expect(tools.locator('[data-version=before]:visible mark')).toHaveText('<h1>Weekend walks</h1>');
  await expect(tools.locator('[data-version=after]:visible mark')).toHaveText('<h1>River walks</h1>');
  await undoButton().click(); await button('取消').click();
  expect((await calls()).filter(c => c.command === 'undo_change')).toHaveLength(0);
  await undoButton().click(); await button('确认撤销').hover();
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('diff.png') });
  await button('确认撤销').click(); await expect(tools.getByRole('status')).toHaveText('已撤销');
  await back(); await expect(rows.first()).toContainText('已撤销');
  await rows.nth(2).click(); await expect(tools.locator('[data-version=after]:visible')).toContainText('文件不存在');
  await expect(tab('old.txt')).toHaveAttribute('aria-selected', 'true'); await expect(undoButton()).toHaveCount(0);
  await expect(tools.locator('[data-version=before]:visible')).toContainText('Old path');
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('observed.png') });
  await back(); await expect(rows.nth(2)).toContainText('查看后变化 · 只读');
  await rows.last().click(); await expect(tools.locator('.file-diff:visible')).toContainText('不能撤销'); await expect(undoButton()).toHaveCount(0);
  await page.setViewportSize({ width: 320, height: 740 }); await page.getByRole('button', { name: '聊天菜单' }).click();
  await page.getByRole('button', { name: '项目工具', exact: true }).click();
  await back(); await expect(rows.last()).toBeVisible(); await rows.nth(1).click(); await expect(tools.locator('[data-version=before]:visible')).toContainText('文件不存在');
  await undoButton().click(); await expect(tools).toContainText('移除本次新增'); await button('确认撤销').click();
  await expect(tools.getByRole('alert')).toContainText('不能撤销'); await expect(undoButton()).toHaveCount(0);
  await expect(tools.locator('[data-version=after]:visible')).toContainText('Walk by the river.');
  await expect.poll(() => tools.evaluate(el => el.scrollWidth - el.clientWidth)).toBeLessThanOrEqual(1);
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('conflict.png') });
  const undo = (await calls()).filter(c => c.command === 'undo_change'); expect(undo).toHaveLength(2);
  for (const c of undo) expect(Object.keys(c.args).sort()).toEqual(['changeId', 'projectId']);
  await button('收起右栏').click(); await expect(draft).toHaveValue('保留这份草稿'); expect(errors).toEqual([]);
});

test('Z77 file navigation cannot accept a draft before its owner mounts', async ({page}) => {
  // The static textarea can paint while the last classic script is still pending.
  // Hold only that response and try a real key before the normal fill.
  let resume!: () => void;
  const gate = new Promise<void>(resolve => { resume = resolve; });
  await page.route('**/chat/main.js', async route => { await gate; await route.continue(); }, {times:1});
  const request = page.waitForRequest('**/chat/main.js');
  const frame = page.frameLocator('iframe');
  const field = frame.locator('[data-role=composer]');
  const {row, draft, calls, errors} = await open(page, async () => {
    try {
      await request;
      await expect(field).toBeVisible();
      await expect(frame.locator('[data-chat-view][data-desktop]')).toHaveCount(0);
      expect.soft(await field.isEditable(), 'unbound textarea must not accept input').toBe(false);
      await field.focus();await page.keyboard.type('x');
      expect.soft(await field.inputValue()).toBe('');
    } finally { resume(); }
  });
  await expect(frame.locator('[data-chat-view][data-history-mode=scratch]')).toBeVisible();
  await expect(draft).toBeEditable();await expect(draft).toHaveValue('保留这份草稿');
  await row('src').click();await row('slow.md').click();
  await expect.poll(async () => (await calls()).filter(c => c.command === 'read_file').length).toBe(1);
  await page.locator('[data-area=main]').nth(1).click();await expect(row('other.md')).toBeVisible();
  await page.evaluate(() => Reflect.get(window,'inspectorTest').release());
  await expect(draft).toHaveValue('');await page.locator('[data-area=main]').first().click();
  await expect(draft).toHaveValue('保留这份草稿');
  expect((await calls()).filter(c => !['list_files','read_file'].includes(c.command))).toEqual([]);
  expect(errors).toEqual([]);
});
