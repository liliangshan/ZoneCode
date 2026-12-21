import { expect, test, type Page } from '@playwright/test';
import type { RuntimeState, Target } from '../../src/shell/projects';

const projectId = 'feed0672-59ec-41e3-b07f-ff5cfe7ced25';
const path = '/workspace/second/website';

/** Replace only the desktop boundary, keeping one stable main PID and a separately controlled parallel slot. */
async function runtimeDesktop(page: Page, language: 'de' | 'zh-cn', missing = false) {
  const requests: unknown[] = [];
  const reads: string[] = [];
  const errors: string[] = [];
  page.on('pageerror', error => errors.push(error.message));
  const main: RuntimeState = { projectId, chatArea: 'main', generation: 1, pid: 501, cwd: path, status: 'idle', failure: null };
  const failed: RuntimeState = { projectId, chatArea: 'parallel', generation: 2, pid: null, cwd: null,
    status: missing ? 'missing' : 'failed', failure: missing ? 'missing' : 'handshake' };
  let current = failed;
  let polls = 0;
  await page.exposeFunction('runtimeContract', (command: string, args: Target & { generation: number }) => {
    switch (command) {
      case 'list_projects': return [{ projectId, displayName: 'website', path, state: 'open', runtimes: [main, failed] }];
      case 'load_preferences': return { language, theme: 'dark', size: 'normal', chatFont: 'inherit', uiFont: 'system' };
      case 'runtime_states': polls++; return [main, current];
      case 'retry_runtime': {
        requests.push(args);
        // Polling deliberately returns the old failed generation until the test releases the new one.
        return { ...failed, status: 'starting', failure: null, generation: 3, pid: 503 };
      }
      case 'load_area': {
        reads.push(args.chatArea);
        return { projectId, chatArea: args.chatArea, state: 'open', messages: [], draft: { text: '', attachments: [] },
          queue: { queueId: args.chatArea, version: 1, paused: null, items: [] } };
      }
      default: errors.push(command); throw new Error('unexpected command');
    }
  });
  await page.addInitScript(() => {
    if (window === window.top) Object.assign(window, { isTauri: true, __TAURI_INTERNALS__: { invoke: Reflect.get(window, 'runtimeContract') } });
  });
  await page.goto('/');
  if ((page.viewportSize()?.width ?? 1000) < 680) await page.locator('.topbar > .icon-button').first().click();
  await expect(page.locator('.folder-name')).toHaveText('website');
  return {
    requests, reads, errors,
    /** Count reads separately from lifecycle commands so stale replies can be observed deterministically. */
    polls: () => polls,
    /** The renderer may display idle only after this replacement state is observed. */
    ready() { current = { ...main, chatArea: 'parallel', generation: 3, pid: 503 }; },
  };
}

test('native runtime: retry one generation, ignore delayed failure and preserve the adjacent draft', async ({ page }, info) => {
  await page.setViewportSize({ width: 1090, height: 700 });
  const recorder = await runtimeDesktop(page, 'zh-cn');
  const main = page.locator('[data-area=main] .small-status');
  const other = page.locator('[data-area=parallel] .small-status');
  await expect(main).toHaveAttribute('title', `空闲 · PID 501 · ${path}`);
  await expect(other).toHaveText('启动失败');
  await expect(page.locator('.runtime-error')).toHaveText('CLI 初始化失败，请检查版本和上下文。');
  expect(recorder.reads).toEqual([]);
  await page.locator('[data-area=main]').click();
  const draft = page.frameLocator('iframe').locator('textarea[data-role=composer]');
  await draft.fill('保留在主区');
  await page.locator('.disclosure').click();
  await page.locator('.disclosure').click();
  await expect(page.locator('.layout-notice')).toContainText('CLI 空闲');
  const retry = page.getByRole('button', { name: '重试并行任务区' });
  await retry.hover();
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('failed.png') });
  await retry.click();
  await expect(other).toHaveText('启动中');
  await expect(page.locator('.retry, .runtime-error')).toHaveCount(0);
  const before = recorder.polls();
  await expect.poll(recorder.polls).toBeGreaterThan(before);
  await expect(other).toHaveText('启动中');
  recorder.ready();
  await expect(other).toHaveAttribute('title', `空闲 · PID 503 · ${path}`);
  await expect(main).toHaveAttribute('title', `空闲 · PID 501 · ${path}`);
  await expect(draft).toHaveValue('保留在主区');
  await page.locator('[data-area=parallel]').click();
  await expect(draft).toHaveValue('');
  await page.locator('[data-area=main]').click();
  await expect(draft).toHaveValue('保留在主区');
  expect(recorder.requests).toEqual([{ projectId, chatArea: 'parallel', generation: 2 }]);
  expect(recorder.reads).toEqual(['main', 'parallel', 'main']);
  expect(recorder.errors).toEqual([]);
});

test('native runtime: narrow German failure and retry fit the original sidebar', async ({ page }, info) => {
  await page.setViewportSize({ width: 320, height: 680 });
  const recorder = await runtimeDesktop(page, 'de');
  await page.locator('.retry').hover();
  await expect(page.locator('.runtime-error')).toContainText('Version und Kontext prüfen');
  await expect(page.locator('.retry')).toBeInViewport({ ratio: 1 });
  const sizes = await page.locator('.project-tree, .runtime-error, .area-link, .small-status').evaluateAll(nodes =>
    nodes.map(el => el.scrollWidth - el.clientWidth));
  expect(Math.max(...sizes)).toBeLessThanOrEqual(1);
  await expect(page.locator('[data-status=failed]')).toHaveText('Start fehlgeschlagen');
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('narrow.png') });
  expect(recorder.requests).toEqual([]);
  expect(recorder.errors).toEqual([]);
});

test('native runtime: a missing executable keeps both destinations without automatic retry', async ({ page }) => {
  const recorder = await runtimeDesktop(page, 'zh-cn', true);
  await expect(page.locator('.area-link')).toHaveCount(2);
  await expect(page.locator('[data-area=parallel]')).toContainText('待安装');
  await page.locator('[data-area=parallel]').click();
  await expect(page.locator('.layout-notice')).toContainText('CLI 待安装');
  await expect.poll(recorder.polls).toBeGreaterThan(0);
  await expect(page.locator('.runtime-error')).toHaveText('未找到 CLI，请安装后重试。');
  expect(recorder.requests).toEqual([]);
  expect(recorder.errors).toEqual([]);
});
