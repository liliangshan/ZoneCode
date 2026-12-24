import { expect, test, type Page } from '@playwright/test';
import type { Target } from '../../src/shell/projects';

const projectId = 'a94c705c-ed57-4a62-bc72-9c47c79d3c4d';
const archiveId = 'd1a9a54e-2ba9-4fcd-b8c4-dc93d2358fe5';
const attachment = 'SehrLangerDateiname'.repeat(7) + '.ts';
const longTask = 'SehrLangerTestauftrag'.repeat(7);

/** Exercise the production iframe and sidebar; only the Tauri transport is replaced. */
async function desktop(page: Page, scenario: 'normal' | 'late' | 'invalid' = 'normal') {
  const calls: string[] = [];
  const errors: string[] = [];
  page.on('pageerror', error => errors.push(error.message));
  let release!: () => void;
  const promise = new Promise<void>(resolve => { release = resolve; });
  const gate = { promise, resolve: release };
  let reads = 0;
  await page.exposeFunction('loadFixture', async (command: string, target: Target) => {
    if (command !== 'load_area') calls.push(command);
    switch (command) {
      case 'list_projects': return [
        { projectId, path: '/workspace/a/web', displayName: 'WebApp', state: 'open' },
        { projectId: archiveId, path: '/missing/b/web', displayName: 'Archiviertes-Projekt-Dokumentation-Langtext', state: 'archived' },
        { projectId: '746a232d-f4df-43e6-910b-51defb814651', path: '/closed', displayName: 'closed', state: 'closed' },
      ];
      case 'load_preferences': return null;
      case 'save_preferences': return null;
      case 'list_providers': return [];
      case 'load_area': break;
      default: throw new Error(`Unexpected command ${command}`);
    }
    const { projectId: id, chatArea } = target;
    calls.push(`${id}:${chatArea}`);
    const n = ++reads;
    if (scenario === 'invalid' && (Reflect.get(target, 'retry') === true) !== (n > 1)) {
      errors.push('Only explicit retries may recheck failed preparation');
    }
    if (scenario === 'late' && n === 1) await gate.promise;
    if (scenario === 'invalid' && n === 1) throw new Error('private storage details');
    const messages = [
      { id: 'request', role: 'user', createdAt: 1, segments: [{ id: 'body', kind: 'text', text: '/run once' }] },
      { id: 'recovered:one', role: 'assistant', createdAt: 2, segments: [{ id: 'body', kind: 'text', text: `${id === archiveId ? '归档' : '本地'} ${chatArea} · 记录 ${n}` }] },
      { id: 'recovered:two', role: 'assistant', createdAt: 3, segments: [], outcome: 'cancelled' },
    ];
    if (id === archiveId) return { ...target, state: 'archived', messages };
    return { projectId: scenario === 'invalid' && n === 2 ? archiveId : id, chatArea, state: 'open', messages,
      draft: { text: `草稿 ${chatArea} · 保留原文`, attachments: [{ resourceId: 'opaque', name: attachment }] },
      queue: { queueId: chatArea, version: 8, paused: 'unknown', items: [
        { itemId: 'one', sequence: 1, revision: 3, state: 'unknown', text: '核对上次执行结果', attachments: [] },
        { itemId: 'two', sequence: 2, revision: 1, state: 'waiting', text: longTask, attachments: [] },
      ] } };
  });
  await page.addInitScript(() => {
    if (window === window.top) Object.assign(window, { isTauri: true, __TAURI_INTERNALS__: { invoke: Reflect.get(window, 'loadFixture') } });
  });
  await page.setViewportSize({ width: 1100, height: 740 });
  await page.goto('/');
  await expect(page.locator('.folder-name .truncate')).toHaveText(['WebApp', 'closed']);
  await expect(page.locator('[data-closed] .closed-label')).toHaveText('已关闭');
  await expect(page.locator('[data-closed] .area-link')).toHaveCount(0);
  expect(calls).toEqual(['list_projects', 'load_preferences']);
  return { calls, errors, gate, chat: page.frameLocator('iframe') };
}

test('open: restore once, no submit or resend, locale changes only status and chrome', async ({ page }, info) => {
  const { calls, errors, chat } = await desktop(page);
  await page.locator('[data-area=main]').click();
  const input = chat.locator('[data-role=composer]');
  await expect(input).toHaveValue('草稿 main · 保留原文');
  await expect(input).not.toBeEditable();
  await input.press('Enter');
  await expect(input).toHaveValue('草稿 main · 保留原文');
  await expect(chat.locator('[data-id]')).toHaveCount(3);
  await expect(chat.locator('[data-id=request]')).toHaveText('/run once');
  await expect(chat.locator('[data-id=request] button:not(.user-message-copy), [data-queue-action]:not([data-queue-action=toggle])')).toHaveCount(0);
  await expect(chat.locator('[data-state=unknown]')).toContainText('待核对');
  await expect(chat.locator('[data-id="recovered:two"]')).toHaveText('任务已取消');
  const toggle = chat.locator('[data-queue-action=toggle]');
  await toggle.click();
  await expect(toggle).toHaveAttribute('aria-expanded', 'false');
  await toggle.click();
  await page.locator('.gear-anchor > button').click();
  await page.locator('[data-menu=settings]').click();
  await page.locator('[data-preference=language]').selectOption('de');
  await expect(chat.locator('[data-id="recovered:two"]')).toHaveText('Aufgabe abgebrochen');
  await page.keyboard.press('Escape');
  await page.setViewportSize({ width: 320, height: 680 });
  await expect(chat.locator('.task-queue__paused')).toBeVisible();
  await expect(chat.locator('[data-state=waiting] .task-queue__text')).toHaveAttribute('title', longTask);
  await chat.locator('.attachment-pill').hover();
  await expect(chat.locator('.attachment-pill')).toHaveAttribute('title', attachment);
  await expect(input).toHaveValue('草稿 main · 保留原文');
  expect(await chat.locator('body').evaluate(el => el.scrollWidth)).toBe(320);
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(320);
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('narrow.png') });
  expect(calls).toEqual(['list_projects', 'load_preferences', `${projectId}:main`, 'list_providers', 'save_preferences']);
  expect(errors).toEqual([]);
});

test('archive: no queue or composer, no catalog or launch, only original history across selections', async ({ page }, info) => {
  const { calls, errors, chat } = await desktop(page);
  await page.locator('.archive').click();
  const archive = page.locator('[data-archived]');
  await archive.locator('.folder-name').hover();
  await expect(archive.locator('.folder-name')).toHaveAttribute('title', '/missing/b/web');
  await archive.locator('[data-area=parallel]').click();
  await expect(chat.locator('[data-id="recovered:one"]')).toHaveText('归档 parallel · 记录 1');
  await expect(chat.locator('[data-role=composer-shell]')).toBeHidden();
  await expect(page.locator('.layout-notice')).toContainText('已归档');
  await page.locator('.history-actions > button').click();
  await expect(page.locator('.history-menu button')).toHaveCount(2);
  await page.locator('.history-menu button').first().click();
  await page.locator('.history-search input').fill('归档');
  await expect(page.locator('.history-search output')).toHaveText('1/1');
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('archive.png') });
  await archive.locator('[data-area=main]').click();
  await expect(chat.locator('[data-id="recovered:one"]')).toHaveText('归档 main · 记录 2');
  await archive.locator('[data-area=parallel]').click();
  await expect(chat.locator('[data-id="recovered:one"]')).toHaveText('归档 parallel · 记录 3');
  await expect(chat.locator('[data-id]')).toHaveCount(3);
  expect(calls).toEqual(['list_projects', 'load_preferences', `${archiveId}:parallel`, `${archiveId}:main`, `${archiveId}:parallel`]);
  expect(errors).toEqual([]);
});

test('late reply after main → parallel → main cannot replace the newer view', async ({ page }) => {
  const { calls, errors, gate, chat } = await desktop(page, 'late');
  await page.locator('[data-area=main]').click();
  await expect.poll(() => calls.length).toBe(3);
  await page.locator('[data-area=parallel]').click();
  await expect(chat.locator('[data-role=composer]')).toHaveValue('草稿 parallel · 保留原文');
  await page.locator('[data-area=main]').click();
  await expect(chat.locator('[data-id="recovered:one"]')).toHaveText('本地 main · 记录 3');
  gate.resolve();
  await page.evaluate(() => new Promise<void>(resolve => requestAnimationFrame(() => requestAnimationFrame(() => resolve()))));
  await expect(chat.locator('[data-id="recovered:one"]')).toHaveText('本地 main · 记录 3');
  await expect(chat.locator('[data-id]')).toHaveCount(3);
  expect(calls).toEqual(['list_projects', 'load_preferences', `${projectId}:main`, `${projectId}:parallel`, `${projectId}:main`]);
  expect(errors).toEqual([]);
});

test('invalid read and foreign projection each fail closed until an explicit retry', async ({ page }) => {
  const { calls, errors, chat } = await desktop(page, 'invalid');
  await page.locator('[data-area=main]').click();
  for (const attempt of [1, 2]) {
    await expect.poll(() => calls.length).toBe(2 + attempt);
    const alert = page.getByRole('alert');
    await expect(alert).toHaveCount(1);
    await expect(alert).toContainText('未发送任务');
    await expect(alert).not.toContainText('private storage details');
    await expect(page.locator('iframe')).toHaveCount(0);
    await alert.locator('button').click();
  }
  await expect(chat.locator('[data-id="recovered:one"]')).toHaveText('本地 main · 记录 3');
  await expect(page.getByRole('alert')).toHaveCount(0);
  expect(calls.slice(2)).toEqual(Array(3).fill(`${projectId}:main`));
  expect(errors).toEqual([]);
});
