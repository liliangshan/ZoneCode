import { expect, test, type Page } from '@playwright/test';
import type { NativePreferences, Provider } from '../../src/settings/preferences';

/** Connect the real shell to a test-only IPC recorder. OS storage is verified separately in Rust. */
async function desktopContract(page: Page, failure?: 'read' | 'write') {
  const calls: string[] = [];
  const writes: NativePreferences[] = [];
  const providers: Provider[] = [];
  const projectId = '3f96be86-8d74-443c-aba2-974c65ca691e';
  let preferences: NativePreferences = {
    schemaVersion: 1, theme: 'dark', language: null, size: 'normal', uiFont: 'system', chatFont: 'inherit',
    startup: false, finished: false, question: true, authorization: false, browserUpload: 'ask', shortcuts: { send: 'Enter' },
  };
  await page.exposeFunction('storageContract', async (command: string, args: { preferences: NativePreferences; provider: Provider }) => {
    calls.push(command);
    switch (command) {
      case 'list_projects':
        return [{ projectId, displayName: '双区测试', path: '/workspace/test', state: 'open' }];
      case 'load_area':
        return { ...args, state: 'open', messages: [], draft: { text: '', attachments: [] },
          queue: { queueId: crypto.randomUUID(), version: 1, paused: null, items: [] } };
      case 'load_preferences':
        if (failure === 'read') throw new Error('fixture: unreadable preferences');
        return preferences;
      case 'save_preferences':
        writes.push(args.preferences);
        if (failure === 'write') throw new Error('fixture: preferences not saved');
        preferences = args.preferences;
        return null;
      case 'list_providers':
        if (failure === 'read') throw new Error('fixture: unreadable model pair');
        return providers;
      case 'add_provider':
        if (failure === 'write') throw new Error('fixture: provider not saved');
        providers.push(args.provider);
        return null;
      default: throw new Error(`unexpected command: ${command}`);
    }
  });
  await page.addInitScript(() => {
    if (window !== window.top) return;
    localStorage.setItem('zonecode.language', 'fr');
    Object.assign(window, { isTauri: true, __TAURI_INTERNALS__: { invoke: Reflect.get(window, 'storageContract') } });
  });
  await page.goto('/');
  await expect(page.locator('.folder-name')).toHaveText('双区测试');
  return { calls, writes, projectId, providers };
}

/** Use the same gear menu as a desktop user, independently of the current locale. */
async function settings(page: Page) {
  await page.locator('.gear-anchor > button').click();
  await page.locator('[data-menu=settings]').click();
  await expect(page.locator('.settings-dialog')).toBeVisible();
}

/** Fill only public metadata. The application has no model connection or key field in this milestone. */
async function add(page: Page, name: string) {
  await page.locator('[data-category=providers]').click();
  await page.locator('[data-launch=add]').hover();
  await page.locator('[data-launch=add]').click();
  await page.locator('[name=name]').fill(name);
  await page.locator('[name=protocol]').click();
  await page.getByRole('option', { name: 'v1-response' }).click();
  for (const id of ['local/one', 'local/two']) {
    await page.locator('[name=modelId]').fill(id);
    await page.locator('[name=modelId]').press('Enter');
  }
  await page.locator('.provider-form [type=submit]').click();
}

test('storage IPC contract: index-only startup, stable routing, preferences and provider receipts', async ({ page }, info) => {
  await page.setViewportSize({ width: 1120, height: 780 });
  const { calls, writes, projectId, providers } = await desktopContract(page);
  expect(calls).toEqual(['list_projects', 'load_preferences']);
  await expect(page.locator('html')).toHaveAttribute('lang', 'zh-cn');
  await expect(page.locator('html')).toHaveAttribute('data-theme', 'dark');
  await page.locator('[data-area=parallel]').click();
  await expect(page.locator('.chat-mount')).toHaveAttribute('data-target', `${projectId}:parallel`);
  await page.locator('[data-area=main]').click();
  await expect(page.locator('.chat-mount')).toHaveAttribute('data-target', `${projectId}:main`);
  await settings(page);
  await page.getByRole('button', { name: '浅色', exact: true }).click();
  await page.locator('[data-preference=language]').selectOption('de');
  await page.locator('.settings-segments').last().locator('button').last().click();
  await expect.poll(() => writes.length).toBe(3);
  expect(writes[0]?.language).toBeNull();
  expect(writes[2]).toMatchObject({ theme: 'light', language: 'de', size: 'largest', question: true, shortcuts: { send: 'Enter' } });
  expect(await page.evaluate(() => localStorage.getItem('zonecode.language'))).toBe('fr');
  const name = 'Lokaler Modellanbieter '.repeat(6).trim();
  await add(page, name);
  await expect(page.locator('.provider-row')).toBeFocused();
  expect(providers).toHaveLength(1);
  expect(providers[0]).toEqual({ id: expect.any(String), name, protocol: 'v1-response', models: ['local/one', 'local/two'] });
  expect(calls.filter(c => c === 'list_providers')).toHaveLength(1);
  await page.reload();
  await expect(page.locator('html')).toHaveAttribute('lang', 'de');
  await expect(page.locator('html')).toHaveAttribute('data-theme', 'light');
  await expect(page.locator('html')).toHaveCSS('font-size', '17px');
  await settings(page);
  await expect(page.locator('[data-preference=language]')).toHaveValue('de');
  await page.locator('.settings-note').last().scrollIntoViewIfNeeded();
  await expect(page.locator('.settings-note').last()).toContainText('Das System speichert');
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('general.png') });
  await page.locator('[data-category=providers]').click();
  await expect(page.locator('.provider-row')).toHaveAttribute('title', name);
  await page.locator('.provider-row').hover();
  await expect(page.locator('.settings-note')).toContainText('Verbindung nicht getestet');
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('providers.png') });
  await page.setViewportSize({ width: 320, height: 600 });
  await expect(page.locator('.settings-content')).toBeInViewport();
  expect(await page.locator('.settings-content').evaluate(el => el.scrollWidth - el.clientWidth)).toBeLessThanOrEqual(1);
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('narrow.png') });
  await page.keyboard.press('Escape');
  await page.locator('.topbar > .icon-button').first().click();
  await page.locator('[data-area=parallel]').click();
  await expect(page.locator('.chat-mount')).toHaveAttribute('data-target', `${projectId}:parallel`);
});

test('storage IPC contract: distinguish full disk, uncertain save and incompatible format without retry', async ({ page }, info) => {
  const full = '磁盘空间不足，本次更改未保存。请释放空间后重试。';
  const uncertain = '磁盘同步失败，保存结果待核对。请重启后检查列表，避免重复添加。';
  const newer = '当前版本不支持此数据格式，原文件未改动。请用兼容版本打开。';
  await page.addInitScript(({ full, uncertain, newer }) => {
    if (window !== window.top) return;
    const failures = [full, uncertain];
    const calls: string[] = [];
    const ids: string[] = [];
    Object.assign(window, { isTauri: true, storageActions: calls, providerIds: ids, __TAURI_INTERNALS__: {
      /** Reproduce native rejections, recording the identity of each explicit save attempt. */
      async invoke(command: string, args: { provider: Provider }) {
        if (command === 'load_preferences' || command === 'save_preferences') return null;
        if (command === 'list_projects' || command === 'list_providers') return [];
        calls.push(command);
        if (command === 'choose_workspace') throw newer;
        if (command === 'add_provider') {
          ids.push(args.provider.id);
          throw failures.shift();
        }
        throw new Error(`unexpected command: ${command}`);
      },
    } });
  }, { full, uncertain, newer });
  await page.setViewportSize({ width: 1024, height: 760 });
  await page.goto('/');
  await page.locator('.project-tools .nav-button').first().click();
  const alert = page.getByRole('alert');
  await expect(alert).toHaveText(newer);
  await expect(page.locator('[data-project]')).toHaveCount(0);
  await page.keyboard.press('Escape');
  await settings(page);
  await page.locator('[data-preference=language]').selectOption('de');
  await page.locator('.settings-segments').last().locator('button').last().click();
  await page.setViewportSize({ width: 320, height: 740 });
  const name = 'Anbieter mit langem Namen '.repeat(5).trim();
  await add(page, name);
  await expect(alert).toHaveText(/Zu wenig Speicherplatz/);
  await page.locator('.provider-form [type=submit]').click();
  await expect(alert).toHaveText(/Speichern nicht bestätigt/);
  await expect(page.locator('[name=name]')).toHaveValue(name);
  await expect(page.locator('.model-chip')).toHaveText(['local/one','local/two']);
  await expect(page.locator('.provider-row')).toHaveCount(0);
  await expect(page.locator('.provider-form [type=submit]')).toBeFocused();
  await expect(page.locator('.provider-form [type=submit]')).toBeInViewport({ ratio: 1 });
  await expect(alert).toBeInViewport({ ratio: 1 });
  expect(await page.locator('.settings-content').evaluate(el => el.scrollWidth - el.clientWidth)).toBeLessThanOrEqual(1);
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('uncertain.png') });
  await page.keyboard.press('Escape');
  await expect(page.locator('.provider-empty')).toBeVisible();
  await expect(page.locator('[data-launch=add]')).toBeFocused();
  const ids: string[] = await page.evaluate(() => Reflect.get(window, 'providerIds'));
  expect(ids).toHaveLength(2);
  expect(ids[0]).toBeTruthy();
  expect(ids[1]).toEqual(ids[0]);
  expect(await page.evaluate(() => Reflect.get(window, 'storageActions'))).toEqual(['choose_workspace', 'add_provider', 'add_provider']);
});

test('storage IPC contract: unreadable preferences and model files are never replaced with defaults', async ({ page }) => {
  const { calls } = await desktopContract(page, 'read');
  await settings(page);
  await page.getByRole('button', { name: '浅色', exact: true }).click();
  await expect(page.getByRole('alert')).toContainText('无法读取系统偏好');
  await page.locator('[data-category=providers]').click();
  await expect(page.getByRole('alert')).toContainText('模型配置读取失败');
  await expect(page.locator('.provider-empty, [data-launch=add]')).toHaveCount(0);
  expect(calls).toEqual(['list_projects', 'load_preferences', 'list_providers']);
});

test('storage IPC contract: one failure message per change, no false success or lost provider input', async ({ page }, info) => {
  const { providers, calls } = await desktopContract(page, 'write');
  await settings(page);
  await page.getByRole('button', { name: '浅色', exact: true }).click();
  await expect(page.getByRole('alert')).toContainText('系统偏好保存失败');
  await expect(page.locator('html')).toHaveAttribute('data-theme', 'light');
  await page.setViewportSize({ width: 320, height: 660 });
  await add(page, '未保存的本地配置');
  await expect(page.getByRole('alert')).toContainText('供应商保存失败。输入已保留');
  await expect(page.locator('[name=name]')).toHaveValue('未保存的本地配置');
  await expect(page.locator('.model-chip')).toHaveText(['local/one','local/two']);
  await expect(page.locator('.provider-form [type=submit]')).toBeEnabled();
  expect(await page.locator('.settings-content').evaluate(el => el.scrollWidth - el.clientWidth)).toBeLessThanOrEqual(1);
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('failure.png') });
  expect(providers).toHaveLength(0);
  expect(calls.filter(c => c === 'add_provider')).toHaveLength(1);
});
