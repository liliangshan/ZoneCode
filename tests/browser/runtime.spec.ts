import { expect, test, type Page } from '@playwright/test';
import { desktop } from './executionDesktop';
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
  await page.exposeFunction('runtimeContract', (command: string, args: Target & { generation: number; path?: string }) => {
    if (command === 'list_files' && args.projectId === projectId && args.path === '') return [];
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

test('A lost model connection can be restarted from the chat after its review', async ({ page }, info) => {
  const { chat, submit, push, calls, errors } = await desktop(page, 'zh-cn');
  await page.evaluate(() => { Object.assign(Reflect.get(window, 'probe'), { structured: true }); });
  await submit();
  await push({ type: 'text', segment: 0, delta: '我会把方案写到项目根目录。', modelRequestId: 'req1' });
  await push({ type: 'relayIssue', code: 'ZC_NETWORK' });
  await push({ type: 'taskState', phase: 'review' });
  await page.evaluate(() => { Object.assign(Reflect.get(window, 'probe'), { failed: true, loss: true }); });
  await push({ type: 'terminal', outcome: 'unknown' });
  // An unknown result is reviewed first, exactly as in the project list.
  const notice = page.locator('.chat-stopped'), restart = notice.getByRole('button', { name: '重新启动' });
  await expect(page.locator('.area-row .small-status').first()).toHaveText('待核对');
  await expect(notice).toHaveCount(0);
  await expect(chat.locator('[data-task-phase=review]')).toContainText('模型服务连接中断。 结果不明，请核对。未自动重发。');
  await page.evaluate(() => Reflect.get(window, 'probe').elsewhere('stop'));
  await expect(restart).toBeVisible(); await expect(notice).toContainText('CLI 已停止');
  const reply = chat.locator('[data-task-phase=review]');
  await expect(reply).toContainText('已跳过，结果未知'); await expect(reply).toContainText('模型服务连接中断。');
  await expect(reply).not.toContainText('请核对');
  const input = chat.locator('[data-role=composer]'), send = chat.locator('[data-role=send]');
  await input.fill('继续'); await expect(send).toBeDisabled();
  await page.screenshot({ path: info.outputPath('stopped.png') });
  await page.setViewportSize({ width: 420, height: 900 }); await page.emulateMedia({ colorScheme: 'light' });
  expect(await notice.evaluate(e => e.scrollWidth - e.clientWidth)).toBeLessThanOrEqual(1);
  await page.screenshot({ path: info.outputPath('stopped-narrow.png') });
  await restart.click();
  await expect(notice).toHaveCount(0); await expect(send).toBeEnabled(); await expect(input).toHaveValue('继续');
  // One restart, and neither the lost task nor the draft was sent by it.
  const sent = (await calls()).map(call => call.command);
  expect(sent.filter(name => name === 'retry_runtime')).toHaveLength(1);
  expect(sent.filter(name => name === 'submit_execution')).toHaveLength(1);
  expect(errors).toEqual([]);
});

test('A reviewed, skipped batch stays paused until the CLI is restarted and Resume is clicked', async ({ page }, info) => {
  const { chat, input, send, submit, push, calls, errors } = await desktop(page, 'zh-cn');
  await page.evaluate(() => Object.assign(Reflect.get(window, 'probe'), { structured: true, loss: true, skippedBatch: true }));
  const queue = chat.locator('[data-role=task-queue]'), reply = chat.locator('[data-task-phase=review]');
  const resume = queue.locator('[data-queue-action=pause]');
  const retry = queue.getByRole('button', { name: '重启 CLI' });
  await submit(); await input.fill('1');
  await push({ type: 'taskState', phase: 'review', elapsedMs: 42 });
  await page.evaluate(() => { Reflect.get(window, 'probe').failed = true; });
  await push({ type: 'terminal', outcome: 'unknown' });
  await expect(page.locator('.area-row .small-status').first()).toHaveText('待核对');
  await expect(reply).toContainText('待核对'); await expect(resume).toHaveCount(0); await expect(retry).toHaveCount(0);
  const hold = queue.getByRole('button', { name: '停止并保持暂停' });
  await hold.hover(); await page.screenshot({ path: info.outputPath('before-review.png') });
  await hold.click();
  await expect(queue).toContainText('已跳过，结果未知'); await expect(queue).toContainText('已暂停');
  const restart = page.locator('.chat-stopped button');
  await expect(restart).toBeVisible(); await expect(send).toBeDisabled(); await expect(resume).toHaveCount(0);
  await expect(reply).toContainText('已跳过，结果未知'); await expect(reply).not.toContainText('待核对');
  await retry.hover(); await page.screenshot({ path: info.outputPath('skipped.png') });
  await page.setViewportSize({width:320,height:840}); await page.emulateMedia({colorScheme:'light'});
  await expect(retry).toBeInViewport();
  expect(await queue.evaluate(el=>el.scrollWidth-el.clientWidth)).toBeLessThanOrEqual(1);
  await page.screenshot({path:info.outputPath('skipped-narrow.png')});
  await retry.click(); await expect(retry).toHaveCount(0);
  await expect(resume).toHaveText('继续'); await expect(input).toHaveValue('1');
  await resume.hover(); await page.screenshot({ path: info.outputPath('resume.png') });
  await resume.click(); await expect(queue).not.toContainText('已暂停');
  await expect(send).toBeEnabled(); await expect(input).toHaveValue('1');
  await page.setViewportSize({ width: 1120, height: 740 });
  await page.locator('[data-area=parallel]').click(); await expect(reply).toHaveCount(0);
  await page.locator('[data-area=main]').click(); await expect(reply).toContainText('已跳过，结果未知');
  await expect(reply).not.toContainText('待核对'); await expect(retry).toHaveCount(0);
  expect((await calls()).map(c => c.command === 'change_queue' ? c.args.change.action : c.command))
    .toEqual(['submit_execution', 'watch_execution', 'review', 'retry_runtime', 'resume']);
  expect(errors).toEqual([]);
});

test('The chat says that the model no longer sees the earlier conversation', async ({ page }, info) => {
  const { chat, submit, push, errors } = await desktop(page, 'zh-cn');
  const notice = page.locator('.chat-stopped');
  await expect(notice).toHaveCount(0);
  await page.evaluate(() => { Object.assign(Reflect.get(window, 'probe'), { contextLost: true }); });
  await expect(notice).toContainText('原会话无法恢复，已开始新会话'); await expect(notice.getByRole('button')).toHaveCount(0);
  await page.screenshot({ path: info.outputPath('lost.png') });
  await page.setViewportSize({ width: 420, height: 900 }); await page.emulateMedia({ colorScheme: 'light' });
  expect(await notice.evaluate(e => e.scrollWidth - e.clientWidth)).toBeLessThanOrEqual(1);
  await page.screenshot({ path: info.outputPath('lost-narrow.png') });
  // It does not stop anything, and goes once the new conversation has a finished task.
  await submit(); await push({ type: 'terminal', outcome: 'succeeded' });
  await page.evaluate(() => { Object.assign(Reflect.get(window, 'probe'), { contextLost: false }); });
  await expect(notice).toHaveCount(0); await expect(chat.locator('[data-role=composer]')).toBeEnabled();
  expect(errors).toEqual([]);
});

test('Retries of a model request are one line that follows what happens', async ({ page }, info) => {
  const { chat, submit, push, errors } = await desktop(page, 'zh-cn');
  await page.evaluate(() => { Object.assign(Reflect.get(window, 'probe'), { structured: true }); });
  await submit();
  const notes = chat.locator('.task-process-note');
  const retry = (state: string, attempt: number, status: number | null, request = 'req1') => push({ type: 'retry', request, state, attempt, max: 10, status });
  await push({ type: 'text', segment: 0, delta: '我先看一下目录。', modelRequestId: 'req0' });
  await retry('waiting', 1, null); await expect(notes).toHaveText('无法连接模型服务。 正在重试（1/10）…');
  await retry('waiting', 2, 504); await expect(notes).toHaveText('模型服务返回 HTTP 504。 正在重试（2/10）…');
  await page.screenshot({ path: info.outputPath('retry.png') });
  await retry('recovered', 2, 504); await expect(notes).toHaveText('模型服务已恢复，共重试 2 次。');
  await push({ type: 'text', segment: 1, delta: '目录里有三个文件。', modelRequestId: 'req1' });
  await retry('waiting', 1, 502, 'req2'); await expect(notes).toHaveCount(2);
  await page.setViewportSize({ width: 420, height: 900 }); await page.emulateMedia({ colorScheme: 'light' });
  expect(await notes.last().evaluate(e => e.scrollWidth - e.clientWidth)).toBeLessThanOrEqual(1);
  await page.screenshot({ path: info.outputPath('retry-narrow.png') });
  // A stopped task no longer claims to be retrying.
  await push({ type: 'taskState', phase: 'cancelled' }); await push({ type: 'terminal', outcome: 'cancelled' });
  await expect(notes.last()).toHaveText('重试已停止。');
  expect(errors).toEqual([]);
});

test('Top bar restarts an idle CLI in place, disables while running, and model disconnect keeps Force Continue available', async ({ page }) => {
  const { chat, submit, push, calls, errors } = await desktop(page, 'zh-cn');
  await page.evaluate(() => { Object.assign(Reflect.get(window, 'probe'), { structured: true }); });
  const topbar = page.locator('.layout-notice');
  const restart = topbar.getByRole('button', { name: '重启 CLI' });
  await expect(restart).toBeVisible();
  await expect(restart).toBeEnabled();
  await restart.click();
  await expect.poll(async () => (await calls()).filter(c => c.command === 'restart_runtime').length).toBe(1);
  await expect(restart).toBeEnabled();

  // While running, the top bar restart link stays visible but disabled.
  await submit();
  await expect(topbar).toContainText('CLI 运行中');
  await expect(restart).toBeDisabled();

  // Model disconnect on a live CLI leaves it idle with Force Continue instead of forcing a CLI restart.
  await push({ type: 'relayIssue', code: 'ZC_NETWORK' });
  await push({ type: 'taskState', phase: 'review' });
  await page.evaluate(() => { Object.assign(Reflect.get(window, 'probe'), { loss: true }); });
  await push({ type: 'terminal', outcome: 'unknown' });
  const queue = chat.locator('[data-role=task-queue]');
  await expect(queue.getByRole('button', { name: '强制继续' })).toBeVisible();
  await expect(queue.getByRole('button', { name: '重启 CLI' })).toHaveCount(0);
  await expect(restart).toBeDisabled();
  expect(errors).toEqual([]);
});
