import { expect, test, type Locator, type Page } from '@playwright/test';
import type { StoredProject } from '../../src/bridge/storage';
import type { ProjectCommand } from '../../src/shell/ProjectActions';

const id = 'c226aaa3-bc0c-44c1-a16e-b97e4d9be13b';
const other = 'e478eba0-9827-4d64-a949-78cd5acd57cc';
const path = '/workspace/app/website';
const label = '项目导航 · 新版';
type Request = { projectId?: string; chatArea?: string; expected?: string; action?: { kind: ProjectCommand; name?: string }; child?: string };

/** Keep the actual project list, chat, modal and menu. Only native disk and picker replies are simulated. */
async function desktop(page: Page, narrow = false, savedAreas = false, remember = false) {
  type Selection = { projectId: string; chatArea: string };
  let lastWorkspace: Selection | null = null;
  const saved: Selection[] = [];
  const providerId = crypto.randomUUID(), revision = crypto.randomUUID();
  const rows: StoredProject[] = [
    { projectId: other, path: '/workspace/docs', displayName: 'docs', state: 'open' },
    { projectId: id, path, displayName: 'website', state: 'open' },
  ];
  const reads: string[] = [];
  const calls: Request[] = [];
  const picks: Request[] = [];
  const errors: string[] = [];
  let reject: ProjectCommand | undefined;
  let cancel = false;
  page.on('pageerror', error => errors.push(error.message));
  const ipc: string[] = [];
  await page.exposeFunction('projectContract', (command: string, args: Request) => {
    ipc.push(command);
    if (command === 'load_preferences') return { theme: 'dark', language: narrow ? 'de' : 'zh-cn', size: 'normal', uiFont: 'system', chatFont: 'inherit' };
    if (command === 'list_projects') {
      const projects = rows.filter(row => !row.removed);
      return savedAreas ? { setup: { finished: true }, projects, ...(remember ? {lastWorkspace} : {}) } : projects;
    }
    if (remember && command==='remember_workspace') {
      expect(Object.keys(args).sort()).toEqual(['chatArea','projectId']);
      lastWorkspace={projectId:args.projectId!,chatArea:args.chatArea!};
      saved.push(lastWorkspace);
      return;
    }
    if (savedAreas && command === 'list_providers') return [{ id: providerId, revision, enabled: true,
      name: '本地样例', protocol: 'anthropic', models: ['local/main', 'local/parallel'] }];
    if (command === 'runtime_states') return rows.flatMap(row => row.runtimes ?? []);
    if (command === 'choose_workspace') {
      picks.push(args);
      if (cancel) { cancel = false; return null; }
      if (args.child) {
        const projectId = '7a8c05ed-edbf-421a-9905-78f0ae266434';
        const row: StoredProject = { projectId, path: `/workspace/${args.child}`, displayName: args.child, state: 'open',
          runtimes: (['main', 'parallel'] as const).map((chatArea, index) => ({
            projectId, chatArea, generation: index + 1, status: 'starting', failure: null, pid: null, cwd: null,
          })) };
        rows.push(row);
        return row;
      }
      const picked = rows.find(row => row.projectId === id)!;
      picked.removed = false;
      if (picked.state === 'closed') picked.state = 'open';
      return picked;
    }
    const row = rows.find(item => item.projectId === args.projectId);
    if (row && command === 'load_area' && row.state !== 'closed' && !row.removed) {
      reads.push(`${row.projectId}:${args.chatArea}`);
      return { ...args, state: row.state, messages: [{ id: 'first', role: 'user', createdAt: 1,
        segments: [{ id: 'body', kind: 'text', text: `${row.projectId === id ? '原记录' : '文档'} · ${args.chatArea}` }] }],
        ...(row.state !== 'open' ? {} : savedAreas ? {
          selection: { normal: { providerId, modelId: `local/${args.chatArea}` }, taskFlow: null, compaction: null },
          policy: { reasoningEffort: 'auto', permissionMode: 'acceptEdits', autoCompact: false },
          queue: { queueId: `${row.projectId}:${args.chatArea}`, version: 1, paused: 'manual', items: [
            { itemId: `later-${args.chatArea}`, sequence: 1, revision: 1, state: 'waiting', text: `待办 ${args.chatArea}`, attachments: [] }] },
          draft: { text: `草稿 ${args.chatArea}`, attachments: [] },
        } : { queue: { queueId: 'original', version: 1, paused: null, items: [] }, draft: { text: '', attachments: [] } }) };
    }
    if (row && command === 'project_action' && args.action && args.expected === row.state && !row.removed) {
      calls.push(args);
      const { kind, name } = args.action;
      if (reject === kind) { reject = undefined; throw new Error('private disk details'); }
      switch (kind) {
        case 'pin': case 'unpin': row.pinned = kind === 'pin'; break;
        case 'rename': row.displayName = name!; break;
        case 'close': row.state = 'closed'; break;
        case 'archive': row.state = 'archived'; break;
        case 'restore': case 'reopen': row.state = 'open'; break;
        case 'remove': row.removed = true; break;
      }
      return row;
    }
    errors.push(command);
    throw new Error('Unexpected project command');
  });
  await page.addInitScript(() => {
    if (window === window.top) Object.assign(window, { isTauri: true, __TAURI_INTERNALS__: { invoke: Reflect.get(window, 'projectContract') } });
  });
  await page.setViewportSize(narrow ? { width: 320, height: 650 } : { width: 1050, height: 710 });
  await page.goto('/');
  if (narrow) await page.locator('.topbar > .icon-button').first().click();
  const site = page.locator(`[data-project="${path}"]`);
  await expect(site).toHaveCount(1);
  return { site, ipc, calls, reads, picks, errors, rows, saved, chat: page.frameLocator('iframe').locator('[data-id=first]'),
    /** Reject exactly the next requested mutation without applying it. */
    fail(kind: ProjectCommand) { reject = kind; },
    /** Simulate cancellation inside the OS dialog, not in the name form. */
    cancelPicker() { cancel = true; },
  };
}

/** Target a specific project even if the active chat or the list order changes. */
async function action(page: Page, row: Locator, kind: ProjectCommand) {
  await row.locator('.more-project').click();
  await page.locator(`[data-command=${kind}]`).click();
}

test('last workspace: restore the selected area by ID without a new pick, submit or switch', async ({page},info)=>{
  const {site,rows,saved,chat,reads,errors,calls,picks,ipc}=await desktop(page,false,true,true);
  await expect(page.locator('.welcome')).toBeVisible();
  await site.locator('[data-area=main]').click();await expect(chat).toContainText('原记录 · main');
  await site.locator('[data-area=parallel]').click();await expect(chat).toContainText('原记录 · parallel');
  await site.locator('.disclosure').click();await page.getByRole('textbox',{name:'搜索项目'}).fill('docs');
  rows.reverse();rows[0]!.displayName='另一个显示名';
  await page.reload();
  await expect(site.locator('[data-area=parallel]')).toHaveAttribute('aria-current','page');
  await expect(page.locator('.destination .truncate')).toHaveText('另一个显示名');
  await expect(chat).toContainText('原记录 · parallel');
  await expect(page.frameLocator('iframe').locator('[data-role=composer]')).toHaveValue('草稿 parallel');
  await expect(page.frameLocator('iframe').locator('[data-state=waiting]')).toContainText('待办 parallel');
  await page.locator('.topbar').screenshot({path:info.outputPath('restored.png')});
  expect(saved).toEqual([{projectId:id,chatArea:'main'},{projectId:id,chatArea:'parallel'}]);
  expect(reads.every(r=>r.startsWith(id+':'))).toBe(true);
  await page.locator('[data-project="/workspace/docs"] [data-area=main]').click();await expect(chat).toContainText('文档 · main');
  await page.setViewportSize({width:320,height:710});await page.reload();
  await expect(chat).toContainText('文档 · main');await expect(page.locator('.sidebar')).toHaveCount(0);
  await expect(page.locator('.destination .truncate')).toHaveText('docs');
  expect(saved.at(-1)).toEqual({projectId:other,chatArea:'main'});
  expect(ipc.filter(c=>['submit_execution','change_conversation','retry_runtime'].includes(c))).toEqual([]);
  expect(calls).toEqual([]);expect(picks).toEqual([]);expect(errors).toEqual([]);
});

test('last workspace: closed, closing, archived and removed targets do not open or steal selection',async({page})=>{
  const {site,saved,rows,reads,chat,errors}=await desktop(page,false,true,true);
  await site.locator('[data-area=parallel]').click();await expect(chat).toContainText('原记录 · parallel');
  await expect.poll(()=>saved.length).toBe(1);
  const original=rows[1]!;
  for(const patch of [{state:'closed'},{closing:{kind:'close',token:crypto.randomUUID()}},{state:'archived'},{removed:true}] as const){
    const count=reads.length;
    rows[1]={...original,...patch};await page.reload();await expect(page.locator('.welcome')).toBeVisible();
    await expect(page.locator('iframe')).toHaveCount(0);expect(reads).toHaveLength(count);
    if('state' in patch && patch.state==='archived'){
      await page.locator('button.archive').click();await site.locator('[data-area=main]').click();
      await expect(chat).toContainText('原记录 · main');
    }
  }
  expect(saved).toHaveLength(1);expect(errors).toEqual([]);
});

test('sidebar shows projects immediately and filters the loaded list without desktop calls', async ({ page }, info) => {
  const { ipc, site, errors } = await desktop(page);
  const sidebar = page.locator('.sidebar');
  const search = sidebar.getByRole('textbox', { name: '搜索项目' });
  const open = sidebar.getByRole('button', { name: '打开项目' });
  const rows = sidebar.locator('[data-project]');
  await expect(search).toBeVisible();
  await expect(search).not.toBeFocused();
  await expect(rows).toHaveCount(2);
  await expect(sidebar.locator('.sidebar-brand img')).toHaveJSProperty('complete', true);
  expect(await sidebar.locator('.sidebar-brand img').evaluate(img => (img as HTMLImageElement).naturalWidth)).toBeGreaterThan(0);
  const heading = (await sidebar.getByRole('heading', { name: '项目', exact: true }).boundingBox())!;
  const button = (await open.boundingBox())!;
  expect(Math.abs(heading.y + heading.height / 2 - button.y - button.height / 2)).toBeLessThan(1);
  expect(button.x).toBeGreaterThan(heading.x + heading.width);
  await open.hover();
  await sidebar.screenshot({ path: info.outputPath('sidebar.png') });
  const startup = ipc.slice();
  expect(startup.filter(c => c === 'list_projects')).toHaveLength(1);
  await search.fill('  /APP/WEB  ');
  await expect(rows).toHaveCount(1);
  await expect(site).toBeVisible();
  const clear = sidebar.getByRole('button', { name: '清空搜索' });
  await clear.hover();
  await sidebar.screenshot({ path: info.outputPath('filter.png') });
  await clear.click();
  await expect(search).toBeFocused();
  await expect(search).toHaveValue('');
  await expect(rows).toHaveCount(2);
  await search.fill('nothing matches');
  await expect(sidebar.getByText('没有匹配的项目')).toHaveCount(1);
  await search.press('Escape');
  await expect(search).toBeFocused();
  await expect(search).toHaveValue('');
  await expect(rows).toHaveCount(2);
  expect(ipc).toEqual(startup);
  expect(errors).toEqual([]);
});

test('pin, rename, search and reopen the same folder without rebuilding the current chat', async ({ page }, info) => {
  const { site, reads, calls, errors, chat } = await desktop(page);
  await site.locator('[data-area=parallel]').click();
  await expect(chat).toHaveText('原记录 · parallel');
  await site.locator('.folder-name').click({ button: 'right' });
  await page.locator('[data-command=rename]').hover();
  await expect(page.locator('.project-menu [role=menuitem]')).toHaveCount(5);
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('menu.png') });
  await page.locator('[data-command=pin]').click();
  await expect(page.locator('[data-project]').first()).toHaveAttribute('data-pinned', 'true');
  await action(page, site, 'rename');
  const input = page.locator('[name=projectName]');
  await input.fill(`  ${label}  `);
  await input.press('Enter');
  await expect(site.locator('.folder-name')).toHaveText(label);
  await expect(page.locator('.destination .truncate')).toHaveAttribute('title', path);
  await expect(chat).toHaveText('原记录 · parallel');
  await action(page, site, 'unpin');
  await expect(page.locator('.folder-name').first()).toHaveText('docs');
  const search = page.locator('.project-tools input');
  for (const term of ['导航', '/APP/WEB']) {
    await search.fill(term);
    await expect(page.locator('[data-project]')).toHaveCount(1);
    await expect(site).toBeVisible();
  }
  await search.press('Escape');
  expect(reads).toEqual([`${id}:parallel`]);
  expect(calls[1]).toEqual({ projectId: id, expected: 'open', action: { kind: 'rename', name: label } });
  await page.locator('.project-open .nav-button').click();
  await expect(chat).toHaveText('原记录 · main');
  await page.locator('.project-open .nav-button').click();
  await expect(site).toHaveCount(1);
  await expect(site.locator('.folder-name')).toHaveText(label);
  expect(reads).toEqual([`${id}:parallel`, `${id}:main`]);
  expect(errors).toEqual([]);
});

test('archive picker reveals only the existing restore action, including under a filter', async ({ page }, info) => {
  const { site, reads, calls, errors, chat, fail } = await desktop(page);
  await page.locator('[data-project="/workspace/docs"] .folder-name').click();
  await expect(chat).toHaveText('文档 · main');
  await action(page, site, 'archive');
  const restore = site.locator('.restore-project');
  await expect(restore).toBeFocused();
  await page.locator('.archive').click();
  await expect(site).toHaveCount(0);
  const search = page.getByRole('textbox', { name: '搜索项目' });
  await search.fill('website');
  await expect(restore).toBeVisible();
  await expect(page.locator('.archive')).toHaveAttribute('aria-expanded', 'true');
  await search.press('Escape');
  await expect(page.locator('.archive')).toHaveAttribute('aria-expanded', 'false');
  await expect(site).toHaveCount(0);
  await search.fill('docs');
  await page.locator('.project-open .nav-button').click();
  await expect(search).toHaveValue('');
  await expect(restore).toBeFocused();
  await expect(site).toHaveCount(1);
  await expect(page.locator('.restore-project')).toHaveCount(1);
  await expect(chat).toHaveText('文档 · main');
  expect(calls.map(c => c.action?.kind)).toEqual(['archive']);
  expect(reads).toEqual([`${other}:main`]);
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('archive.png') });
  await site.locator('[data-area=parallel]').click();
  await expect(chat).toHaveText('原记录 · parallel');
  await expect(page.locator('.layout-notice')).toContainText('已归档');
  fail('restore');
  await restore.click();
  await expect(site.getByRole('alert')).toContainText(path);
  await expect(site).toHaveAttribute('data-archived', 'true');
  await restore.click();
  await expect(site.locator('.restore-project')).toHaveCount(0);
  await expect(chat).toHaveText('原记录 · main');
  await expect(page.locator('.archive')).toContainText('（0）');
  expect(calls.at(-1)).toEqual({ projectId: id, expected: 'archived', action: { kind: 'restore' } });
  expect(errors).toEqual([]);
});

test('close keeps the recent row, remove requires confirmation, reselect uses the same ID', async ({ page }) => {
  const { site, calls, errors, chat } = await desktop(page);
  await site.locator('.folder-name').click();
  await action(page, site, 'close');
  await expect(site.locator('.closed-label')).toHaveText('已关闭');
  await expect(site.locator('.area-link')).toHaveCount(0);
  await expect(page.locator('iframe')).toHaveCount(0);
  await page.reload();
  await expect(site.locator('.closed-label')).toHaveText('已关闭');
  await site.locator('.folder-name').click();
  await expect(chat).toHaveText('原记录 · main');
  await action(page, site, 'remove');
  await expect(page.locator('.project-dialog')).toContainText('保留项目文件和两区记录');
  await page.keyboard.press('Escape');
  await expect(site).toBeVisible();
  await action(page, site, 'remove');
  await page.locator('.project-dialog [type=submit]').click();
  await expect(site).toHaveCount(0);
  await expect(page.locator('iframe')).toHaveCount(0);
  await page.locator('.project-open .nav-button').click();
  await expect(page.locator('.chat-mount')).toHaveAttribute('data-target', `${id}:main`);
  await expect(chat).toHaveText('原记录 · main');
  expect(calls.map(c => c.action?.kind)).toEqual(['close', 'reopen', 'remove']);
  expect(errors).toEqual([]);
});

test('close and archive across reload: search read-only history, restore both saved areas without submitting', async ({ page }, info) => {
  const { site, calls, errors } = await desktop(page, false, true);
  const otherRow = page.locator('[data-project="/workspace/docs"]');
  const chat = page.frameLocator('iframe');
  async function checkArea(area: 'main' | 'parallel') {
    await site.locator(`[data-area=${area}]`).click();
    await expect(chat.locator('[data-role=composer]')).toHaveValue(`草稿 ${area}`);
    await expect(chat.locator('[data-state=waiting]')).toContainText(`待办 ${area}`);
    await expect(chat.locator('[data-role=composer-normal-chip]')).toContainText(`local/${area}`);
  }
  await checkArea('main'); await checkArea('parallel');
  await action(page, otherRow, 'close'); await expect(otherRow.locator('.closed-label')).toBeVisible();
  await action(page, site, 'archive'); await expect(site.locator('.restore-project')).toBeVisible();
  await page.reload();
  await expect(otherRow.locator('.closed-label')).toBeVisible(); await expect(site).toHaveCount(0);
  await expect(page.locator('.archive')).toContainText('（1）'); await page.locator('.archive').click();
  await site.locator('[data-area=parallel]').click(); await expect(page.locator('.layout-notice')).toContainText('已归档');
  await expect(chat.locator('[data-id=first]')).toContainText('原记录 · parallel');
  await expect(chat.locator('[data-role=composer-shell]')).toBeHidden(); await expect(chat.locator('[data-state=waiting]')).toHaveCount(0);
  await page.locator('.history-actions > button').click(); await page.getByRole('button', {name:'搜索记录'}).click();
  await page.locator('.history-search input').fill('原记录'); await expect(page.locator('.history-search output')).toHaveText('1/1');
  await page.screenshot({ path: info.outputPath('read-only.png') });
  await page.keyboard.press('Escape'); await site.locator('.restore-project').click();
  await expect(site.locator('.restore-project')).toHaveCount(0);
  await checkArea('main'); await checkArea('parallel');
  expect(calls.map(c => c.action?.kind)).toEqual(['close', 'archive', 'restore']); expect(errors).toEqual([]);
});

test('new folder accepts a single leaf, cancellation retains the input and uses no renderer path', async ({ page }) => {
  const { picks, cancelPicker, errors } = await desktop(page);
  await page.getByRole('button', { name: '新建文件夹' }).click();
  const input = page.locator('[name=projectName]');
  await input.fill('../outside');
  await input.press('Enter');
  await expect(page.getByRole('alert')).toContainText('不要输入路径');
  expect(picks).toHaveLength(0);
  await input.fill('  新目录  ');
  cancelPicker();
  await input.press('Enter');
  await expect.poll(() => picks.length).toBe(1);
  await expect(input).toBeEnabled();
  await expect(input).toHaveValue('  新目录  ');
  await input.press('Enter');
  await expect(page.locator('.destination .truncate')).toHaveAttribute('title', '/workspace/新目录');
  const created = page.locator('[data-project="/workspace/新目录"]');
  await expect(created.locator('.disclosure')).toHaveAttribute('aria-expanded', 'true');
  await expect(created.locator('[data-area=main]')).toHaveAttribute('aria-current', 'page');
  await expect(created.locator('.area-link')).toHaveText(['主工作区启动中', '并行任务区启动中']);
  await expect(page.locator('.sidebar-foot .nav-button')).toHaveAccessibleName('远程办公');
  await expect(page.frameLocator('iframe').locator('.chat-header, .session-panel')).toHaveCount(0);
  expect(picks).toEqual(Array(2).fill({ language: 'zh-cn', child: '新目录' }));
  expect(errors).toEqual([]);
});

test('narrow drawer: keyboard, long labels, one failed save and Escape keep the correct focus', async ({ page }, info) => {
  const { site, fail, errors } = await desktop(page, true);
  const search = page.locator('.project-tools input');
  await search.fill('/workspace/'.repeat(12));
  await page.locator('.project-tools .search button').hover();
  const widths = await page.locator('.sidebar, .project-tools, .project-open, .project-open button, .project-tree').evaluateAll(nodes =>
    nodes.map(n => n.scrollWidth - n.clientWidth));
  expect(Math.max(...widths)).toBeLessThanOrEqual(1);
  await page.screenshot({ path: info.outputPath('narrow-filter.png') });
  await search.press('Escape');
  await expect(search).toHaveValue('');
  await expect(site).toBeVisible();
  const more = site.locator('.more-project');
  await more.focus();
  await page.keyboard.press('Enter');
  await page.keyboard.press('ArrowDown');
  await expect(page.locator('[data-command=rename]')).toBeFocused();
  await page.keyboard.press('Enter');
  const input = page.locator('[name=projectName]');
  const value = 'Lange Projektbezeichnung für schmale Seitenleisten '.repeat(2);
  await input.fill(value);
  fail('rename');
  await input.press('Enter');
  await expect(page.getByRole('alert')).toHaveCount(1);
  await expect(page.getByRole('alert')).not.toContainText('private disk details');
  await expect(input).toHaveValue(value);
  await expect(site.locator('.folder-name')).toHaveText('website');
  const dialog = page.locator('.project-dialog');
  expect(await dialog.evaluate(el => el.scrollWidth - el.clientWidth)).toBeLessThanOrEqual(1);
  await expect(dialog.locator('[type=submit]')).toBeInViewport({ ratio: 1 });
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('narrow.png') });
  await page.keyboard.press('Escape');
  await expect(dialog).toHaveCount(0);
  await expect(page.locator('.sidebar')).toBeVisible();
  await expect(more).toBeFocused();
  expect(errors).toEqual([]);
});
