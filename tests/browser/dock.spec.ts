import { expect, test } from '@playwright/test';
import { project, widen } from './dockPanel';

test('Right panel: files open in tabs and leave the message, the selection and the tree alone', async ({ page }, info) => {
  const { tools, chat, draft, row, tab, calls, long, errors } = await project(page);
  await expect(tab('文件目录')).toHaveAttribute('aria-selected', 'true');
  await expect(tab('概览')).toHaveCount(0);
  await expect(tools.getByRole('button', { name: '关闭标签 · 文件目录' })).toHaveCount(0);
  await draft.fill('保留这份草稿'); await draft.evaluate((el: HTMLTextAreaElement) => { el.setAttribute('data-original', 'true'); el.setSelectionRange(1, 3); });
  await row('src').click(); await row('part-50.ts').click();
  await expect(tab('part-50.ts')).toHaveAttribute('aria-selected', 'true');
  await expect(tools.locator('.source-lines:visible')).toContainText('300');
  await tab('文件目录').click();
  await expect(row('src')).toHaveAttribute('aria-expanded', 'true');
  await expect(row('part-50.ts')).toHaveAttribute('aria-selected', 'true');
  await expect(row('part-50.ts')).toBeInViewport();
  // The same file again shows the tab that is there. Equal names show their folder.
  await row('part-50.ts').click(); await tab('文件目录').click();
  await row('index.ts').click(); await expect(tab('index.ts')).toBeVisible();
  await tab('文件目录').click(); await row('pages').click(); await row('index.ts').first().click();
  await expect(tab('pages/index.ts')).toHaveAttribute('aria-selected', 'true'); await expect(tab('src/index.ts')).toBeVisible();
  await expect(tools.getByRole('tab')).toHaveCount(4);
  await tab('文件目录').click(); await row(long).click();
  await expect(tab(long)).toBeInViewport({ ratio: 0.9 });
  // Files stay pinned on the left while the other tabs scroll, and none of them lies over it.
  const pinned = (await tab('文件目录').boundingBox())!, strip = (await tools.locator('.dock-scroll').boundingBox())!;
  expect(await tools.locator('.dock-scroll').evaluate(el => el.scrollLeft)).toBeGreaterThan(0);
  expect(pinned.x - (await tools.boundingBox())!.x).toBeLessThan(8);
  expect(pinned.x + pinned.width).toBeLessThanOrEqual(strip.x);
  await expect(tab('文件目录')).toBeInViewport({ ratio: 1 });
  expect(await tools.evaluate(el => el.scrollWidth - el.clientWidth)).toBeLessThanOrEqual(1);
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('tabs.png') });
  // All tabs are in the menu, even those outside the strip.
  await tools.getByRole('button', { name: '全部标签' }).click();
  await expect(page.locator('.dock-menu button')).toHaveCount(5);
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('menu.png') });
  await page.locator('.dock-menu button').filter({ hasText: 'part-50.ts' }).click();
  await expect(tab('part-50.ts')).toBeInViewport();
  // Middle click, the button and Delete all close opened tabs; the pinned Files tab cannot close.
  await tab('文件目录').click({ button: 'middle' }); await expect(tab('文件目录')).toHaveCount(1);
  await tab('part-50.ts').click({ button: 'middle' }); await expect(tab('part-50.ts')).toHaveCount(0);
  await tab('pages/index.ts').hover(); await tools.getByRole('button', { name: '关闭标签 · pages/index.ts' }).click(); await expect(tab('index.ts')).toBeVisible();
  await tab(long).click(); await tab(long).press('Delete');
  await expect(tab('index.ts')).toBeFocused();
  await page.keyboard.press('Home'); await expect(tab('文件目录')).toBeFocused();
  await page.keyboard.press('Delete'); await expect(tab('文件目录')).toBeFocused();
  await page.keyboard.press('End'); await page.keyboard.press('Delete');
  await expect(tools.getByRole('tab')).toHaveText(['文件目录']);
  await expect(tab('文件目录')).toHaveAttribute('aria-selected', 'true');
  await expect(row('docs')).toBeVisible();
  await expect(draft).toHaveAttribute('data-original', 'true'); await expect(draft).toHaveValue('保留这份草稿');
  expect(await draft.evaluate((el: HTMLTextAreaElement) => [el.selectionStart, el.selectionEnd])).toEqual([1, 3]);
  await expect(chat.locator('.attachment-pill')).toHaveCount(0);
  expect(new Set((await calls()).map(c => c.command))).toEqual(new Set(['list_files', 'read_file'])); expect(errors).toEqual([]);
});

test('Right panel: the menu of a tab closes several tabs, and web pages only close by hand', async ({ page }, info) => {
  const { tools, draft, row, tab, long, errors } = await project(page);
  await draft.fill('保留这份草稿');
  const openFile = async (name: string) => { await tab('文件目录').click(); await row(name).click(); await expect(tab(name)).toBeVisible(); };
  const menu = page.locator('.dock-menu'), item = (name: string) => menu.getByRole('menuitem', { name, exact: true });
  await expect(tools.locator('.dock-quick-tools')).not.toContainText('浏览器');
  await page.evaluate(() => Reflect.get(window, 'dockTest').browserOpened());
  await expect(tab('浏览器')).toHaveAttribute('aria-selected', 'true');
  await openFile('readme.md'); await openFile(long);
  // The button of the web page shows without the mouse over it. The page and pinned Files tab have no close menu.
  await page.mouse.move(5, 5);
  await expect(tools.getByRole('button', { name: '关闭标签 · 浏览器' })).toBeVisible();
  await expect(tools.getByRole('button', { name: '关闭标签 · readme.md' })).toBeHidden();
  await tab('浏览器').click({ button: 'right' }); await expect(menu).toHaveCount(0);
  await tab('文件目录').click({ button: 'right' }); await expect(menu).toHaveCount(0);
  await tab(long).click({ button: 'right' }); await expect(item('关闭右侧标签')).toBeDisabled(); await expect(item('关闭其他标签')).toBeEnabled();
  const box = (await menu.boundingBox())!; expect(box.x + box.width).toBeLessThanOrEqual(1440);
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('close.png') });
  await page.keyboard.press('Escape');
  await tab('readme.md').click({ button: 'right' }); await item('关闭右侧标签').click();
  await expect(tools.getByRole('tab')).toHaveText(['文件目录', '浏览器', 'readme.md']); await expect(tab('readme.md')).toHaveAttribute('aria-selected', 'true');
  await tab('readme.md').click({ button: 'right' }); await item('关闭全部标签').click();
  await expect(tools.getByRole('tab')).toHaveText(['文件目录', '浏览器']); await expect(tab('文件目录')).toHaveAttribute('aria-selected', 'true');
  await tools.getByRole('button', { name: '关闭标签 · 浏览器' }).click(); await expect(tools.getByRole('tab')).toHaveText(['文件目录']);
  await expect(draft).toHaveValue('保留这份草稿'); expect(errors).toEqual([]);
});

test('Right panel: scroll positions, refresh, line numbers and the keyboard in the tree', async ({ page }) => {
  const { tools, row, tab, calls, errors } = await project(page);
  await row('docs').focus(); await page.keyboard.press('ArrowRight'); await expect(row('plan.md')).toBeVisible();
  await page.keyboard.press('ArrowRight'); await page.keyboard.press('ArrowDown'); await expect(row('plan.md')).toBeFocused();
  await page.keyboard.press('ArrowLeft'); await expect(row('docs')).toBeFocused();
  await page.keyboard.press('ArrowLeft'); await expect(row('plan.md')).toHaveCount(0);
  await page.keyboard.press('ArrowDown'); await page.keyboard.press('Enter'); await expect(row('part-59.ts')).toBeAttached();
  await row('part-40.ts').scrollIntoViewIfNeeded();
  const panel = tools.locator('#tool-files'), top = await panel.evaluate(el => el.scrollTop); expect(top).toBeGreaterThan(50);
  await row('part-40.ts').click();
  const text = tools.locator('.source-text:visible');
  // Code keeps its lines beside their numbers, and the numbers are not part of the text.
  await expect(text).toHaveAttribute('data-wrap', 'false');
  expect(await text.evaluate(el => el.scrollWidth > el.clientWidth)).toBe(true);
  expect(await text.locator('pre').evaluateAll(rows => rows.map(el => el.scrollHeight))).toEqual([expect.any(Number), expect.any(Number)]);
  const heights = await text.locator('pre').evaluateAll(rows => rows.map(el => el.getBoundingClientRect().height)); expect(Math.abs(heights[0]! - heights[1]!)).toBeLessThan(1);
  await text.evaluate(el => { el.scrollTop = 900; });
  await tab('文件目录').click(); await expect.poll(() => panel.evaluate(el => el.scrollTop)).toBe(top);
  await tab('part-40.ts').click(); await expect.poll(() => text.evaluate(el => el.scrollTop)).toBe(900);
  const before = (await calls('read_file')).length;
  await page.evaluate(() => { Reflect.get(window, 'dockTest').texts['src/part-40.ts'] = Array.from({ length: 200 }, (_, i) => `new ${i + 1}`).join('\n'); });
  await tools.getByRole('button', { name: '刷新' }).click(); await expect(text).toContainText('new 200');
  expect((await calls('read_file')).length).toBe(before + 1); expect(await text.evaluate(el => el.scrollTop)).toBe(900);
  await tools.getByRole('button', { name: '自动换行' }).click(); await expect(text.locator('.source-lines')).toHaveCount(0);
  expect(errors).toEqual([]);
});

test('Right panel: widths, the splitter and the drawer', async ({ page }) => {
  const { tools, row, tab, errors } = await project(page);
  const width = async () => (await tools.boundingBox())!.width, edge = page.getByRole('separator', { name: '调整右栏宽度' });
  await expect.poll(width).toBe(280);
  await row('readme.md').click(); await tab('文件目录').click();
  for (const [size, right] of [[2560, 640], [1920, 480], [1440, 440], [1280, 440]] as const) {
    await page.setViewportSize({ width: size, height: 850 }); await expect.poll(width).toBe(right);
  }
  await page.setViewportSize({ width: 1440, height: 850 });
  await widen(page); await expect.poll(width).toBe(690);
  await edge.focus(); await page.keyboard.press('ArrowRight'); await expect.poll(width).toBe(674);
  await page.setViewportSize({ width: 1280, height: 850 }); await expect.poll(width).toBe(530);
  await page.setViewportSize({ width: 1440, height: 850 }); await expect.poll(width).toBe(674);
  await edge.dblclick(); await expect.poll(width).toBe(440);
  // Below that the panel lies over the chat. Collapsing it keeps its tabs.
  await page.setViewportSize({ width: 1024, height: 850 }); await expect(tools).toBeHidden();
  await page.getByRole('button', { name: '展开右栏' }).click(); await expect(tools).toHaveAttribute('data-drawer', 'true'); await expect(tab('文件目录')).toHaveAttribute('aria-selected', 'true');
  await page.keyboard.press('Escape'); await expect(tools).toBeHidden();
  await page.setViewportSize({ width: 1440, height: 850 }); await expect(tools).toBeVisible(); await expect(tab('文件目录')).toBeVisible();
  await tools.getByRole('button', { name: '收起右栏' }).click(); await expect(tools).toBeHidden();
  await page.getByRole('button', { name: '展开右栏' }).click(); await expect(tab('文件目录')).toBeVisible(); expect(errors).toEqual([]);
});
