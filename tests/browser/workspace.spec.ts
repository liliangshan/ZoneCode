import { expect, test, type Page } from '@playwright/test';

const first = '/workspace/first/website';
const second = '/workspace/second/website';
const long = '/workspace/design/响应式设计与无障碍交互测试项目示例';

/** Use the same controls as the user; wait for the shared renderer, not just the outer iframe. */
async function openSample(page: Page, path: string) {
  const open = page.getByRole('button', { name: '打开项目', exact: true }).first();
  await open.click();
  await page.getByRole('dialog').getByRole('button', { name: path, exact: true }).click();
  await expect(page.locator('.destination .truncate')).toHaveAttribute('title', path);
  await expect(page.locator('.destination .area-symbol')).toHaveAccessibleName('主工作区');
  await expect(page.locator('.destination strong')).toHaveText('新会话');
  await expect(page.locator('iframe')).toHaveCount(1);
  await expect(page.frameLocator('iframe').locator('html')).toHaveAttribute('lang', 'zh-cn');
}

/** Locate a row by its full directory, never the order or the possibly duplicated display name. */
function project(page: Page, path: string) {
  return page.getByRole('region', { name: path, exact: true });
}

/** Read actual, rendered geometry rather than relying on CSS declarations. */
async function dimensions(page: Page) {
  return page.evaluate(() => ['.sidebar', '.center', '.inspector', '.topbar'].map((selector, i) => {
    const box = document.querySelector(selector)?.getBoundingClientRect();
    return box ? Math.round(i === 3 ? box.height : box.width) : 0;
  }));
}

test('main window: same leaf names, disclosure, filtering and real composer sends stay scoped', async ({ page }, info) => {
  const errors: string[] = [];
  page.on('pageerror', e => errors.push(e.message));
  await page.setViewportSize({ width: 1440, height: 933 });
  await page.emulateMedia({ colorScheme: 'dark' });
  await page.goto('/');
  await openSample(page, first);
  const chat = page.frameLocator('iframe');
  const draft = chat.locator('textarea[data-role=composer]');
  const users = chat.locator('[data-role=messages] [data-role=user]');
  const a = project(page, first), b = project(page, second);
  await expect(a.locator('[data-area=main]')).toHaveAttribute('aria-current', 'page');
  await expect(a.locator('[data-area=main]')).toContainText('运行中');
  await expect(a.locator('[data-area=parallel]')).toContainText('待回答');
  expect(await dimensions(page)).toEqual([270, 890, 280, 48]);
  await draft.fill('first main draft');
  await draft.evaluate((el: HTMLTextAreaElement) => el.setSelectionRange(2, 7, 'backward'));
  await openSample(page, second);
  await expect(a.locator('.folder-name')).toHaveText('first/website');
  await expect(b.locator('.folder-name')).toHaveText('second/website');
  await expect(draft).toHaveValue('');
  await draft.fill('second main only');
  await draft.press('Enter');
  await expect(users).toHaveCount(1);
  await expect(users).toHaveText('second main only');
  await expect(page.locator('.destination strong')).toHaveText('second main only');
  await expect(b.locator('[data-area=main] .truncate')).toHaveText('second main only');
  await b.getByRole('button', { name: '重试并行任务区' }).click();
  await expect(b.locator('[data-area=parallel]')).toContainText('启动中');
  await page.screenshot({ path: info.outputPath('same-name.png') });
  await a.locator('[data-area=parallel]').click();
  await expect(page.locator('.destination .area-symbol')).toHaveAccessibleName('并行任务区');
  await expect(page.locator('.destination strong')).toHaveText('新会话');
  await expect(chat.locator('html')).toHaveAttribute('lang', 'zh-cn');
  await expect(users).toHaveCount(0);
  await draft.fill('first parallel only');
  const destination = await page.locator('.chat-mount').getAttribute('data-target');
  await a.locator('.disclosure').hover();
  await a.locator('.disclosure').click();
  await expect(a.locator('[data-area=parallel]')).toBeHidden();
  await expect(page.locator('.destination')).toContainText('first/website');
  await expect(page.locator('.destination strong')).toHaveText('新会话');
  await expect(page.locator('.destination .area-symbol')).toHaveAccessibleName('并行任务区');
  const search = page.getByRole('textbox', { name: '搜索项目' });
  await expect(search).toBeVisible();
  await search.fill('second');
  await expect(a).toHaveCount(0);
  await expect(b.locator('[data-area=parallel]')).toContainText('空闲');
  await expect(page.locator('.chat-mount')).toHaveAttribute('data-target', destination!);
  await expect(draft).toHaveValue('first parallel only');
  await chat.locator('[data-role=send]').click();
  await expect(users).toHaveText('first parallel only');
  await search.press('Escape');
  await a.locator('.disclosure').click();
  await expect(a.locator('[data-area=parallel]')).toHaveAttribute('aria-current', 'page');
  await a.locator('.folder-name').click();
  await expect(draft).toHaveValue('first main draft');
  expect(await draft.evaluate((el: HTMLTextAreaElement) => [el.selectionStart, el.selectionEnd, el.selectionDirection])).toEqual([2, 7, 'backward']);
  await expect(users).toHaveCount(0);
  await b.locator('.folder-name').click();
  await expect(users).toHaveText('second main only');
  await a.locator('[data-area=parallel]').click();
  await expect(users).toHaveText('first parallel only');
  await openSample(page, first);
  await expect(page.locator('[data-project]')).toHaveCount(2);
  await expect(page.locator('iframe')).toHaveCount(1);
  await expect(draft).toHaveValue('first main draft');
  await expect(chat.locator('.chat-header, .session-panel, .top-ad')).toHaveCount(0);
  expect(errors).toEqual([]);
});

test('main window: resizing, right tools and remote entry points preserve the original view', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 933 });
  await page.emulateMedia({ colorScheme: 'light' });
  await page.goto('/');
  await openSample(page, long);
  const chat = page.frameLocator('iframe');
  const draft = chat.locator('textarea[data-role=composer]');
  const changes = page.getByRole('button', { name: '本次修改', exact: true });
  const toggle = chat.locator('[data-role=code-preview-toggle]');
  const text = '保留草稿和选区。'.repeat(15);
  await draft.fill(text);
  await draft.evaluate((el: HTMLTextAreaElement) => { el.setAttribute('data-original', 'true'); el.setSelectionRange(3, 8); });
  await page.getByRole('button', { name: '收起右栏' }).click();
  expect(await dimensions(page)).toEqual([270, 1170, 0, 48]);
  await page.getByRole('button', { name: '聊天菜单' }).click();
  await page.getByRole('button', { name: '项目工具', exact: true }).click();
  await expect(page.locator('.dock-quick-tools button')).toHaveText(['本次修改']);
  await expect(toggle).toHaveCount(0);
  await expect(page.getByRole('tab', { name: '文件目录', exact: true })).toHaveAttribute('aria-selected', 'true');
  await expect(page.locator('#tool-files')).toBeVisible();
  await changes.hover(); await changes.click();
  await expect(page.locator('#tool-changes')).toBeVisible();
  await expect(changes).toHaveAttribute('aria-expanded', 'true');
  // The first entry shows this computer, the other two the open folder. A sample can be looked at, but not offered to a phone.
  for (const [trigger, hint] of [[page.locator('.sidebar-foot .nav-button'), '登录后在这里管理本机的所有项目。'], [page.locator('.remote-button'), '示例项目没有远程状态。'], [chat.locator('[data-role=remote-office-open]'), '示例项目没有远程状态。']] as const) {
    await trigger.click();
    await expect(page.getByRole('dialog')).toContainText('未登录');
    await expect(page.getByRole('dialog')).toContainText(long);
    await expect(page.getByRole('dialog')).toContainText(hint);
    await expect(page.getByRole('dialog').getByRole('button', { name: '连接手机' })).toHaveCount(0);
    await page.keyboard.press('Escape');
    await expect(page.getByRole('dialog')).toHaveCount(0);
  }
  await page.getByRole('button', { name: '收起左栏' }).click();
  await expect(page.locator('.destination .truncate')).toHaveAttribute('title', long);
  await page.getByRole('button', { name: '展开左栏' }).click();
  await page.setViewportSize({ width: 760, height: 740 });
  await expect.poll(() => dimensions(page)).toEqual([270, 490, 0, 48]);
  await page.setViewportSize({ width: 320, height: 420 });
  await expect.poll(() => dimensions(page)).toEqual([0, 320, 0, 48]);
  await expect(page.locator('.remote-button')).toBeInViewport({ ratio: 1 });
  await expect(page.locator('.destination strong')).toHaveText('新会话');
  await expect(page.locator('.destination .area-symbol')).toHaveAccessibleName('主工作区');
  await expect(chat.locator('[data-role=send]')).toBeInViewport({ ratio: 1 });
  await page.getByRole('button', { name: '展开左栏' }).click();
  await expect(project(page, long)).toBeVisible();
  await page.getByRole('button', { name: '收起左栏' }).click();
  await page.getByRole('button', { name: '聊天菜单' }).click();
  await page.getByRole('button', { name: '项目工具', exact: true }).click();
  await expect(page.locator('#tool-changes')).toBeVisible();
  await expect(page.locator('.dock-quick-tools button')).toHaveText(['本次修改']);
  await page.getByRole('button', { name: '收起右栏' }).click();
  await expect(draft).toHaveValue(text);
  await expect(draft).toHaveAttribute('data-original', 'true');
  expect(await draft.evaluate((el: HTMLTextAreaElement) => [el.selectionStart, el.selectionEnd, el.ownerDocument.body.scrollWidth])).toEqual([3, 8, 320]);
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(320);
});

test('main window: simulated picker result, cancellation, duplicate and failure are distinct', async ({ page }) => {
  await page.addInitScript(() => {
    const first = { projectId: crypto.randomUUID(), path: '/tmp/one/website', displayName: 'website', state: 'open' };
    const second = { ...first, projectId: crypto.randomUUID(), path: '/tmp/two/website' };
    const replies = [first, null, first, second];
    Object.assign(window, { isTauri: true, __TAURI_INTERNALS__: {
      /** Feed native-shaped selections to the real shell without touching the user's filesystem. */
      async invoke(command: string, target: { projectId: string; chatArea: string }) {
        if (command === 'load_preferences') return null;
        if (command === 'load_area') return { ...target, state: 'open', messages: [], draft: { text: '', attachments: [] },
          queue: { queueId: `${target.projectId}:${target.chatArea}`, version: 1, paused: null, items: [] } };
        if (command === 'list_projects' || command === 'list_providers' || command === 'list_files') return [];
        if (command !== 'choose_workspace' || replies.length === 0) throw '无法访问所选目录，请检查文件夹是否存在和访问权限。';
        return replies.shift();
      },
    } });
  });
  await page.goto('/');
  const open = page.locator('.project-tools .nav-button').first();
  await open.click();
  await expect(page.locator('.destination .truncate')).toHaveAttribute('title', '/tmp/one/website');
  await expect(page.locator('.layout-notice')).toContainText('CLI 未启动');
  await page.locator('[data-area=parallel]').click();
  const draft = page.frameLocator('iframe').locator('textarea[data-role=composer]');
  await expect(page.frameLocator('iframe').locator('html')).toHaveAttribute('lang', 'zh-cn');
  await draft.fill('Do not lose this');
  await open.click();
  await expect(draft).toHaveValue('Do not lose this');
  await expect(page.locator('.destination strong')).toHaveText('并行任务区');
  await open.click();
  await expect(page.locator('[data-project]')).toHaveCount(1);
  await expect(page.locator('.destination strong')).toHaveText('主工作区');
  await open.click();
  await expect(page.locator('[data-project]')).toHaveCount(2);
  await open.click();
  await expect(page.getByRole('alert')).toContainText('无法访问所选目录');
  await expect(page.locator('.destination .truncate')).toHaveAttribute('title', '/tmp/two/website');
});

test('main window: switching workspaces keeps the chat pane stable and hides the iframe until themed', async ({ page }) => {
  await page.emulateMedia({ colorScheme: 'dark' });
  await page.addInitScript(() => {
    const projectId = crypto.randomUUID();
    const project = { projectId, path: '/tmp/flash/project', displayName: 'project', state: 'open' };
    let holdArea: (() => void) | null = null;
    Object.assign(window, {
      isTauri: true,
      __releaseArea() { holdArea?.(); holdArea = null; },
      __TAURI_INTERNALS__: {
        async invoke(command: string, target: { projectId: string; chatArea: string }) {
          if (command === 'load_preferences') return null;
          if (command === 'list_projects') return [project];
          if (command === 'list_providers') return [];
          if (command === 'last_workspace') return { projectId, chatArea: 'main' };
          if (command === 'load_area') {
            if (target.chatArea === 'parallel') await new Promise<void>(resolve => { holdArea = resolve; });
            return { ...target, state: 'open', messages: [], draft: { text: '', attachments: [] },
              queue: { queueId: `${target.projectId}:${target.chatArea}`, version: 1, paused: null, items: [] } };
          }
          return null;
        },
      },
    });
  });
  let blockNextChat = false;
  const chatGate: { release?: () => void } = {};
  await page.route('**/chat/index.html', async route => {
    if (blockNextChat) {
      blockNextChat = false;
      await new Promise<void>(resolve => { chatGate.release = resolve; });
    }
    await route.continue();
  });
  await page.goto('/');
  await page.locator('[data-area=main]').click();
  const frame = page.locator('.chat-mount iframe');
  await expect(frame).toHaveCount(1);
  await expect(frame).toHaveCSS('visibility', 'visible');
  const pane = page.locator('.chat-pane');
  const initialTop = await pane.evaluate(el => Math.round(el.getBoundingClientRect().top));
  await expect(pane).toHaveCSS('background-color', 'rgb(25, 26, 28)');

  blockNextChat = true;
  await page.locator('[data-area=parallel]').click();
  await expect(page.locator('.layout-notice-slot')).toBeVisible();
  expect(await pane.evaluate(el => Math.round(el.getBoundingClientRect().top))).toBe(initialTop);
  await expect(pane).toHaveCSS('background-color', 'rgb(25, 26, 28)');

  await page.evaluate(() => (window as unknown as { __releaseArea(): void }).__releaseArea());
  await expect(frame).toHaveCount(1);
  await expect(frame).toHaveCSS('visibility', 'hidden');
  await expect(frame).toHaveCSS('color-scheme', 'dark');
  await expect(frame).toHaveCSS('background-color', 'rgba(0, 0, 0, 0)');

  chatGate.release?.();
  await expect(frame).toHaveCSS('visibility', 'visible');
  await expect(page.frameLocator('iframe').locator('html')).toHaveAttribute('data-theme', 'dark');
  await expect(page.frameLocator('iframe').locator('meta[name="color-scheme"]')).toHaveAttribute('content', 'dark light');
  expect(await pane.evaluate(el => Math.round(el.getBoundingClientRect().top))).toBe(initialTop);
});
