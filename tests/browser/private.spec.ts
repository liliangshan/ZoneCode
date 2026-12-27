import { expect, test } from '@playwright/test';
import { project } from './dockPanel';

test('.LLSOAI is listed with its purpose, and .gitignore changes only on request', async ({ page }, info) => {
  const { errors, tools, row, tab, calls } = await project(page);
  await expect(tools.locator('.private-note')).toHaveCount(0);
  expect(await calls('ignore_private')).toEqual([]);
  await page.evaluate(() => {
    const { folders } = Reflect.get(window, 'dockTest');
    folders[''].unshift(['.LLSOAI', true]);
    folders['.LLSOAI'] = [['notes.txt', false]];
  });
  await tools.getByRole('button', { name: '刷新', exact: true }).click();
  const note = tools.locator('.private-note'), add = note.getByRole('button', { name: '加入 .gitignore', exact: true });
  await expect(note).toContainText('敏感数据请保存在 .LLSOAI 目录中。');
  await expect(note).toContainText('还没有屏蔽');
  expect((await calls('ignore_private')).some(call => call.add)).toBe(false);
  for (const colorScheme of ['light', 'dark'] as const) {
    await page.emulateMedia({ colorScheme });
    await page.screenshot({ path: info.outputPath(`private-${colorScheme}.png`) });
  }
  expect(await tools.locator('.dock-panel').filter({ has: page.locator('.file-tree') }).evaluate(node => node.scrollWidth <= node.clientWidth)).toBe(true);

  // A failure is explained, and the button stays for another try. It does not open or select the folder.
  await page.evaluate(() => { Reflect.get(window, 'dockTest').ignoreError = 'conflict'; });
  await add.focus();
  await page.keyboard.press('Enter');
  await expect(note.getByRole('alert')).toHaveText('.gitignore 刚被其他程序修改，请重试。');
  await expect(row('.LLSOAI')).toHaveAttribute('aria-expanded', 'false');
  await page.evaluate(() => { Reflect.get(window, 'dockTest').ignoreError = ''; });
  await add.click();
  // Once covered, the note shows only while the folder is open.
  await expect(note).toHaveCount(0);
  await row('.LLSOAI').click();
  await expect(note).toContainText('.gitignore 已屏蔽此目录');
  await expect(add).toHaveCount(0);
  await page.screenshot({ path: info.outputPath('private-ignored.png') });
  await row('notes.txt').click();
  await expect(tab('notes.txt')).toHaveAttribute('aria-selected', 'true');
  expect((await calls('read_file')).map(call => call.path)).toEqual(['.LLSOAI/notes.txt']);
  expect(errors).toEqual([]);
});
