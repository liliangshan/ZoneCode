import { expect, test, type Locator, type Page } from '@playwright/test';
import { project } from './dockPanel';

/** Press, move and let go like a hand. No event is dispatched by the test. */
async function carry(page: Page, from: Locator, to: Locator, before?: () => Promise<void>) {
  await from.hover();
  await page.mouse.down();
  const a = (await from.boundingBox())!, b = (await to.boundingBox())!;
  await page.mouse.move(a.x + a.width / 2 - 12, a.y + a.height / 2 + 6, { steps: 3 });
  await page.waitForTimeout(60);
  await page.mouse.move(b.x + b.width / 2, b.y + b.height / 2, { steps: 6 });
  await before?.();
  await page.mouse.up();
}

test('Drag: files, a tab behind another and a folder add their paths, and only the paths are sent', async ({ page }, info) => {
  const { tools, chat, draft, row, tab, calls, pills, errors } = await project(page);
  const hint = chat.locator('[data-role=drop-overlay]');
  await draft.fill('按这份方案调整首页');
  await row('docs').click(); await row('src').click(); await row('index.ts').click(); await tab('文件目录').click();
  const read = (await calls('read_file')).length;
  await carry(page, row('旅行 计划 (草稿) #1.md'), draft, async () => {
    await expect(hint).toBeVisible();
    if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('hint.png') });
  });
  await expect(pills).toHaveCount(1); await expect(hint).toBeHidden(); await expect(draft).toBeFocused();
  await carry(page, tab('index.ts'), draft); await expect(pills).toHaveCount(2);
  await expect(tab('文件目录')).toHaveAttribute('aria-selected', 'true');
  // Over the messages counts as well.
  await carry(page, row('docs'), chat.getByText('历史消息')); await expect(pills).toHaveCount(3);
  await expect(row('docs')).toHaveAttribute('aria-expanded', 'true');
  await carry(page, row('a`b.txt'), draft); await expect(pills).toHaveCount(4);
  // The same path again does not add a row.
  await carry(page, row('旅行 计划 (草稿) #1.md'), draft); await expect(pills.first()).toHaveClass(/attachment-pill--repeat/); await expect(pills).toHaveCount(4);
  await expect(draft).toHaveValue('按这份方案调整首页'); await expect(chat.locator('[data-role=context-count]')).toContainText('4/20');
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('paths.png') });
  // Another area and back: the paths belong to the draft.
  await page.locator('[data-area=parallel]').first().click(); await expect(pills).toHaveCount(0);
  await page.locator('[data-area=main]').first().click(); await expect(pills).toHaveCount(4); await expect(draft).toHaveValue('按这份方案调整首页');
  expect((await calls('read_file')).length).toBe(read); expect(await calls('submit_execution')).toEqual([]);
  await draft.press('Enter');
  await expect.poll(async () => (await calls('submit_execution')).length).toBe(1);
  const { input } = (await calls('submit_execution'))[0];
  expect(input.attachments).toEqual([]);
  expect(input.text).toBe('按这份方案调整首页\n\n`docs/旅行 计划 (草稿) #1.md`\n`src/index.ts`\n`docs/`\n`` docs/a`b.txt ``');
  await expect(pills).toHaveCount(0); await expect(draft).toHaveValue('');
  // A path alone is a message too, and goes together with an uploaded file.
  await carry(page, row('plan.md'), draft); await expect(pills).toHaveCount(1);
  const picker = page.waitForEvent('filechooser'); await chat.locator('[data-role=attach-file]').click();
  await (await picker).setFiles({ name: 'note.txt', mimeType: 'text/plain', buffer: Buffer.from('fixture') }); await expect(pills).toHaveCount(2);
  await draft.press('Enter'); await expect.poll(async () => (await calls('submit_execution')).length).toBe(2);
  const second = (await calls('submit_execution'))[1].input; expect(second.text).toBe('`docs/plan.md`'); expect(second.attachments).toHaveLength(1);
  expect(JSON.stringify(await calls('submit_execution'))).not.toContain('docs/plan.md 1'); await expect(tools).toBeVisible(); expect(errors).toEqual([]);
});

test('Drag: other places, Escape, a slash command and a made-up ID add nothing', async ({ page }) => {
  const { chat, draft, row, calls, pills, errors } = await project(page);
  await row('docs').click();
  await carry(page, row('plan.md'), page.locator('.topbar')); await expect(pills).toHaveCount(0);
  await row('plan.md').hover(); await page.mouse.down(); const box = (await draft.boundingBox())!;
  await page.mouse.move(box.x + 30, box.y + 20, { steps: 8 }); await page.keyboard.press('Escape'); await page.mouse.up();
  await expect(chat.locator('[data-role=drop-overlay]')).toBeHidden(); await expect(pills).toHaveCount(0);
  // A page could only guess the ID.
  await draft.evaluate(el => {
    const data = new DataTransfer(); data.setData('application/x-zonecode-path', 'docs/plan.md');
    const event = new Event('drop', { bubbles: true, cancelable: true }); Object.defineProperty(event, 'dataTransfer', { value: data }); el.dispatchEvent(event);
  });
  await expect(pills).toHaveCount(0);
  // The menu does the same without a mouse drag.
  await row('plan.md').click({ button: 'right' }); expect((await page.locator('.dock-menu').boundingBox())!.height).toBeLessThan(150);
  await page.locator('.dock-menu button').filter({ hasText: '添加到聊天' }).click(); await expect(pills).toHaveCount(1);
  await draft.fill('/compact'); await draft.press('Escape'); await draft.press('Enter');
  await expect(draft).toHaveValue('/compact'); await expect(pills).toHaveCount(1); expect(await calls('submit_execution')).toEqual([]);
  // A row being edited in the queue does not take a path.
  await draft.fill('排队的一条'); await draft.press('Enter'); await expect(pills).toHaveCount(0);
  await chat.locator('[data-queue-action=begin]').click(); const editor = chat.locator('[data-role=task-queue] textarea'); await expect(editor).toBeVisible();
  await carry(page, row('plan.md'), editor, async () => { await expect(chat.locator('[data-role=drop-overlay]')).toBeHidden(); });
  await expect(editor).toHaveValue('排队的一条\n\n`docs/plan.md`'); await expect(pills).toHaveCount(0); expect(errors).toEqual([]);
});

test('Drag: the narrow drawer steps aside for the chat and comes back', async ({ page }) => {
  const { draft, row, tab, tools, pills, errors } = await project(page);
  await page.setViewportSize({ width: 760, height: 760 }); await page.getByRole('button', { name: '展开右栏' }).click();
  await expect(tools).toHaveAttribute('data-drawer', 'true');
  await carry(page, row('readme.md'), draft, async () => { await expect(tools).toHaveCSS('opacity', '0'); });
  await expect(pills).toHaveCount(1); await expect(tools).toHaveCSS('opacity', '1'); await expect(tab('文件目录')).toBeVisible(); expect(errors).toEqual([]);
});

test('Drag: files from Finder or Explorer add their paths, and are attached only when the system does not know the path', async ({ page }, info) => {
  const { chat, draft, calls, errors } = await project(page);
  // A queued message shows its attachments in the same style.
  const pills = chat.locator('[data-role=attachments] .attachment-pill');
  const drop = async (names: string[], dropped: { name: string; path: string }[] | null) => {
    await page.evaluate(dropped => { Reflect.get(window, 'dockTest').dropped = dropped; }, dropped);
    await draft.evaluate((el, names) => {
      const data = new DataTransfer(); for (const name of names) data.items.add(new File(['private fixture'], name));
      const event = new Event('drop', { bubbles: true, cancelable: true }); Object.defineProperty(event, 'dataTransfer', { value: data }); el.dispatchEvent(event);
    }, names);
  };
  const at = (path: string) => ({ name: path.replace(/\/$/, '').split('/').pop()!, path });
  // Two spellings of the same accent are one name.
  await drop(['plan.md', 'caf\u00e9.pdf', '素材'], [at('docs/plan.md'), at('/Users/fixture/Downloads/cafe\u0301.pdf'), at('/Users/fixture/素材/')]);
  await expect(pills).toHaveCount(3); await expect(draft).toBeFocused();
  await expect(chat.locator('[data-role=context-count]')).toHaveText('(3/20)');
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('system.png') });
  // The answer belongs to another drag, or there is none: attach as before.
  await drop(['image.txt'], [at('/Users/fixture/other.txt')]); await expect(pills).toHaveCount(4);
  await drop(['web.txt'], null); await expect(pills).toHaveCount(5);
  await expect(chat.locator('[data-role=context-count]')).toContainText('(2/5)');
  await draft.fill('看一下'); await draft.press('Enter');
  await expect.poll(async () => (await calls('submit_execution')).length).toBe(1);
  const { input } = (await calls('submit_execution'))[0];
  expect(input.text).toBe('看一下\n\n`docs/plan.md`\n`/Users/fixture/Downloads/cafe\u0301.pdf`\n`/Users/fixture/素材/`');
  expect(input.attachments).toHaveLength(2);
  await expect(pills).toHaveCount(0); await expect(draft).toHaveValue('');
  // The limit counts every path once.
  const many = Array.from({ length: 22 }, (_, i) => at(`/Users/fixture/${i}.txt`));
  await drop(many.map(file => file.name), many); await expect(pills).toHaveCount(20);
  expect(await calls('read_file')).toEqual([]); expect(errors).toEqual([]);
});
