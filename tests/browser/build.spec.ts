import { expect, test } from '@playwright/test';

test('startup: show a responsive window while the desktop checks the private tools', async ({ page }, info) => {
  const calls: string[] = [];
  let release!: () => void;
  const pending = new Promise<void>(resolve => { release = resolve; });
  await page.exposeFunction('startupIPC', async (command: string) => {
    calls.push(command);
    if (command === 'load_preferences') return null;
    if (command !== 'list_projects') throw new Error('Unexpected startup action');
    await pending;
    return { projects: [], setup: { finished: false } };
  });
  await page.addInitScript(() => {
    if (window === top) Object.assign(window, { isTauri: true, __TAURI_INTERNALS__: { invoke: Reflect.get(window, 'startupIPC') } });
  });
  await page.emulateMedia({colorScheme:'dark'});
  await page.setViewportSize({width:1040,height:700});
  await page.goto('/');
  const status = page.getByRole('status');
  await expect(status).toContainText('启动中');
  await expect(page.locator('dialog, iframe, button')).toHaveCount(0);
  await page.screenshot({path:info.outputPath('startup.png')});
  await page.setViewportSize({width:320,height:360});
  await expect(status).toBeInViewport({ratio:1});
  expect(await status.evaluate(node=>node.scrollWidth-node.clientWidth)).toBe(0);
  await page.screenshot({path:info.outputPath('startup-narrow.png')});
  release();
  await expect(page.locator('.onboarding')).toHaveAttribute('data-step','1');
  await expect(status).toHaveCount(0);
  expect(calls.sort()).toEqual(['list_projects','load_preferences']);
});

for (const width of [320, 1040]) {
  test(`welcome at ${width}px has no login gate and settings distinguishes the runtime`, async ({ page }) => {
    const errors: string[] = [];
    page.on('pageerror', error => errors.push(error.message));
    await page.setViewportSize({ width, height: width === 320 ? 420 : 700 });
    await page.emulateMedia({ colorScheme: width === 320 ? 'dark' : 'light' });
    await page.goto('/');
    await expect(page.getByRole('heading', { name: 'ZoneCode' })).toBeVisible();
    await expect(page.getByRole('dialog')).toHaveCount(0);
    await expect(page.locator('iframe')).toHaveCount(0);
    const open = page.getByRole('main').getByRole('button', { name: '打开项目' });
    await open.hover();
    await open.press('Enter');
    await expect(page.getByRole('dialog')).toContainText('示例项目');
    await page.keyboard.press('Escape');
    await expect(page.getByRole('dialog')).toHaveCount(0);
    if (width === 320) await page.getByRole('button', { name: '展开左栏' }).click();
    await page.getByRole('button', { name: '设置' }).click();
    await page.getByRole('menuitem', { name: '设置' }).click();
    await page.getByRole('dialog').getByRole('button', { name: '关于' }).click();
    const check = page.getByRole('button', { name: '检查运行环境' });
    await check.hover();
    await check.focus();
    await expect(check).toBeFocused();
    await page.keyboard.press('Enter');
    await expect(page.locator('output')).toHaveText('浏览器预览 · 未连接桌面端');
    await check.click();
    expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(width);
    expect(errors).toEqual([]);
  });
}
