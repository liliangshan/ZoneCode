import { expect, test, type Page } from '@playwright/test';
import { project } from './dockPanel';

const folder = '.LLSOAI/zonecode/error/2026-12-26/no-session', file = '09-05-07-004-503-ab12.json';
const menu = (page: Page) => page.locator('.dock-menu');

test('Every row opens in the file manager, by its relative path', async ({ page }, info) => {
  const { errors, row, tab, calls } = await project(page);
  await row('docs').click();
  const label = await page.evaluate(() => /mac/i.test(navigator.platform)) ? '在访达中打开' : '在资源管理器中打开';
  for (const name of ['docs', 'plan.md']) {
    await row(name).click({ button: 'right' });
    await menu(page).getByRole('menuitem', { name: label, exact: true }).click();
    await expect(menu(page)).toHaveCount(0);
  }
  expect((await calls('reveal_file')).map(call => call.path)).toEqual(['docs', 'docs/plan.md']);
  expect(Object.keys((await calls('reveal_file'))[0]).sort()).toEqual(['command', 'path', 'projectId']);
  await expect(tab('plan.md')).toHaveCount(0);

  // A failure shows under its row until the next menu.
  await page.evaluate(() => { Reflect.get(window, 'dockTest').revealError = 'unavailable'; });
  await row('plan.md').click({ button: 'right' });
  if (info.project.name === 'chromium') for (const colorScheme of ['light', 'dark'] as const) {
    await page.emulateMedia({ colorScheme });
    await page.screenshot({ path: info.outputPath(`reveal-${colorScheme}.png`) });
  }
  await menu(page).getByRole('menuitem', { name: label, exact: true }).click();
  const alert = page.locator('.file-tree [role=alert]');
  await expect(alert).toHaveText('项目或文件不可用，请检查目录权限后刷新。');
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('failed.png') });
  await row('docs').click({ button: 'right' });
  await expect(alert).toHaveCount(0);
  expect(errors).toEqual([]);
});

test('Copies of requests can be opened as JSON and dragged by path', async ({ page }, info) => {
  const { errors, tools, row, tab, calls, draft, pills } = await project(page);
  await page.evaluate(({ folder, file }) => {
    const { folders, texts } = Reflect.get(window, 'dockTest');
    folders[''].unshift(['.LLSOAI', true]);
    folders['.LLSOAI'] = [['zonecode', true], ['notes.txt', false]];
    const names = folder.split('/');
    for (let i = 2; i < names.length; i++) folders[names.slice(0, i).join('/')] = [[names[i], true]];
    folders[folder] = [[file, false]];
    texts[`${folder}/${file}`] = '{\n  "status": 503,\n  "response": "busy"\n}\n';
  }, { folder, file });
  await tools.getByRole('button', { name: '刷新', exact: true }).click();
  for (const name of folder.split('/')) await row(name).click();
  await row(file).click({ button: 'right' });
  const items = menu(page).getByRole('menuitem');
  await expect(items.first()).toBeEnabled();
  await expect(items.first()).toBeFocused();
  if (info.project.name === 'chromium') for (const colorScheme of ['light', 'dark'] as const) {
    await page.emulateMedia({ colorScheme });
    await page.screenshot({ path: info.outputPath(`copies-${colorScheme}.png`) });
  }
  await items.first().click();
  await expect(tab(file)).toHaveAttribute('aria-selected', 'true');
  await expect(tools.locator('.source-text:visible')).toContainText('"response": "busy"');
  expect((await calls('read_file')).map(call => call.path)).toEqual([`${folder}/${file}`]);
  await tab('文件目录').click();

  for (const [name, count] of [[file, 1], ['no-session', 2]] as const) {
    await row(name).hover();
    await page.mouse.down();
    const from = (await row(name).boundingBox())!, to = (await draft.boundingBox())!;
    await page.mouse.move(from.x + 40, from.y + 18, { steps: 3 });
    await page.waitForTimeout(60);
    await page.mouse.move(to.x + to.width / 2, to.y + to.height / 2, { steps: 6 });
    await page.mouse.up();
    await expect(pills).toHaveCount(count);
  }
  await draft.press('Enter');
  await expect.poll(async () => (await calls('submit_execution')).length).toBe(1);
  expect((await calls('submit_execution'))[0].input).toMatchObject({ text: `\`${folder}/${file}\`\n\`${folder}/\``, attachments: [] });

  await row('notes.txt').click();
  await expect(tab('notes.txt')).toHaveAttribute('aria-selected', 'true');
  expect(errors).toEqual([]);
});
