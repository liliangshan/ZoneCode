import { expect, test } from '@playwright/test';
import type { Deliveries, DeliveryIssue, Holder } from '../../src/bridge/office';
import { languages, translator } from '../../src/i18n/index.ts';
import { fits, openOffice, pair, type Facts, type Site } from './officeDesktop';

const home = '/demo/local/site', other = '/demo/other/site';
const long = '/demo/clients/客户门户-长期维护分支/packages/multilingual-resources-and-release-notes/portal';
/** Every state that a folder of this computer can have here: held by another app, granted in three ways, free, and not usable. */
const many: Site[] = [...pair.map((site, index) => ({ ...site, granted: index === 1 })),
  { name: 'portal', path: long, granted: true }, { name: 'notes', path: '/demo/notes', granted: true }, { name: 'api', path: '/demo/api' },
  { name: 'tools', path: '/demo/tools', closing: true }, { name: 'last-year', path: '/demo/last-year', state: 'closed' }, { name: 'attic', path: '/demo/attic', state: 'archived' }];
const extension: Holder = { computerId: 'studio', computer: 'Studio', relation: 'undecided', online: true, canPair: true, managed: false, product: 'vscode', workspacePath: 'file:///demo/local/site' };
const paired: Facts = { mode: 'pair', minimumVersion: null, recoveryAvailable: false, actions: ['other'], holders: [extension] };
/** Results of one area that wait for one reason. Without details they belong to another account. */
const issue = (chatArea: DeliveryIssue['chatArea'], cause: DeliveryIssue['cause'], standing: DeliveryIssue['standing'], count: number, own = false): DeliveryIssue => ({
  chatArea, cause, standing, count, records: standing === 'temporarilyUnavailable' ? [] : Array.from({ length: count }, (_, i) => ({ id: `${chatArea}-${cause}-${i}`,
    ...own && { executionId: `00000000-0000-4000-8000-${chatArea}${String(i).padStart(3, '0')}`, status: ['succeeded', 'failed', 'cancelled'][i % 3], occurredAt: Date.UTC(2026, 11, 24, 8, i) } })) });

test('Office: each entry opens the page of its subject, and Escape goes back one level at a time', async ({page},info) => {
  const {panel,account,top,shortcut,button,row,calls,dismiss,settings,errors} = await openOffice(page, true, {}, many);
  const view = (name: 'device' | 'project') => expect(panel).toHaveAttribute('data-view', name), title = panel.locator('.office-title');
  // The entries of the window start with this computer. A row leads to its folder and takes the focus back afterwards.
  await account.click(); await view('device'); await expect(title).toHaveCount(0);
  await row(other).getByRole('button').click(); await view('project'); await expect(title).toHaveText('other/site');
  await expect(button('全部远程项目')).toBeFocused(); await page.keyboard.press('Escape');
  await view('device'); await expect(row(other).getByRole('button')).toBeFocused(); await dismiss();
  await settings(); await view('device'); await row(other).getByRole('button').click(); await view('project'); await dismiss(2);
  // Those of a conversation start with its folder, where the first Escape closes the window as in every other dialog.
  for (const opener of [top, shortcut]) { await opener.click(); await view('project'); await expect(title).toHaveText('local/site'); await dismiss(); }
  await top.click(); await button('全部远程项目').click(); await view('device'); await expect(row(home).getByRole('button')).toBeFocused(); await dismiss();
  // A question is one more level. The page below it stays, and nothing was sent.
  await account.click(); await row('/demo/api').getByRole('button').click(); await button('连接手机').click(); await expect(button('确认授权')).toBeVisible();
  await page.keyboard.press('Escape'); await view('project'); await expect(button('连接手机')).toBeFocused(); await dismiss(2);
  // The focus is back on the account, whose address is shown above it. The row below that address can still be clicked. (WebKit focuses no clicked button.)
  if (info.project.name === 'chromium') { await expect(account).toBeFocused(); await expect(account.getByRole('tooltip')).toBeVisible(); }
  // An archived project cannot be offered to a phone. Its entry shows the computer instead of an empty folder page.
  await page.locator('.archive').click(); await page.locator('[data-project="/demo/attic"] [data-area=main]').click();
  await top.click(); await view('device'); await expect(row('/demo/attic')).toHaveCount(0); await page.keyboard.press('Escape'); await expect(page.locator('dialog')).toHaveCount(0);
  expect(await calls()).toEqual([]); expect(errors).toEqual([]);
});

test('Office: a project switch asks first, changes one folder and keeps its place in the list', async ({page}) => {
  const {panel,account,button,row,network,hold,release,facts,calls,dismiss,errors} = await openOffice(page, true);
  const toggle = (path: string) => row(path).getByRole('switch'), alert = panel.getByRole('alert');
  await account.click(); await expect(toggle(other)).toHaveAccessibleName('远程操作 other/site');
  await expect(toggle(other)).toHaveAttribute('aria-checked', 'false'); await expect(row(other)).toContainText('未授权');
  await toggle(other).click(); await expect(panel.locator('.office-title')).toHaveText('other/site'); await expect(panel).toContainText('一次授权覆盖两个区域');
  await button('取消').click(); await expect(toggle(other)).toBeFocused(); await expect(toggle(other)).toHaveAttribute('aria-checked', 'false'); expect(await calls()).toEqual([]);
  // A decision that was sent cannot be taken back here. Closing the window does not wait for the answer, and does not call it off.
  await toggle(other).click(); await panel.getByLabel('电脑名称').fill('工作电脑'); await hold('authorize'); await button('确认授权').click();
  await expect(button('取消')).toBeDisabled(); await expect(button('确认授权')).toBeDisabled(); await dismiss();
  await account.click(); await expect(row(other)).toContainText('正在核对'); await expect(toggle(home)).toBeDisabled(); await release();
  await expect(toggle(other)).toHaveAttribute('aria-checked', 'true');
  await expect(row(other)).toContainText('主工作区 在线 · 并行任务区 在线'); await expect(row(home)).toContainText('未授权'); await expect(toggle(home)).toHaveAttribute('aria-checked', 'false');
  await toggle(other).click(); await expect(panel).toContainText('本地任务不会停止'); await button('确认解除').click();
  await expect(toggle(other)).toHaveAttribute('aria-checked', 'false'); await expect(toggle(other)).toBeFocused(); expect(await calls()).toEqual(['authorize','revoke']);
  // A refusal is explained on the page of the folder it is about, never next to another one.
  await toggle(other).click(); await network('normal', { refusal: 'rejected' }); await button('确认授权').click();
  await expect(alert).toHaveText('操作未完成，请核对账号和目录后刷新。'); await expect(panel.locator('.office-title')).toHaveText('other/site');
  await button('全部远程项目').click(); await expect(alert).toHaveCount(0); await expect(toggle(other)).toBeDisabled(); await expect(panel).toContainText('待确认');
  await row(home).getByRole('button').click(); await expect(alert).toHaveCount(0); await button('全部远程项目').click();
  await button('刷新').click(); await expect(toggle(other)).toBeEnabled(); await expect(panel).toContainText('0 个已授权 · 0 个在线 · 0 个待处理');
  // The list names the folder that is being decided about, and offers no second decision meanwhile. The late answer moves no page.
  await network('occupied'); await facts(paired); await button('刷新').click(); await expect(row(home)).toContainText('无法确认归属');
  await row(home).getByRole('button').click(); await hold('inspect'); await button('查看占用情况').click(); await button('全部远程项目').click();
  await expect(row(home)).toContainText('正在核对'); await expect(toggle(other)).toBeDisabled(); await release();
  await expect(row(home)).toContainText('待确认'); await expect(toggle(other)).toBeEnabled(); await expect(panel).toHaveAttribute('data-view', 'device');
  await row(home).getByRole('button').click(); await hold('answer'); await button('同一台电脑').click(); await button('全部远程项目').click(); await release();
  await expect(page.locator('.remote-office[aria-busy=false]')).toHaveCount(1); await expect(panel.locator('form')).toHaveCount(0); await expect(panel).toHaveAttribute('data-view', 'device');
  await dismiss(); expect(await calls()).toEqual(['authorize','revoke','authorize','inspect','answer']); expect(errors).toEqual([]);
});

test('Office: the list tells apart what is allowed, what a phone can use now and what needs a decision', async ({page},info) => {
  const {panel,account,button,row,network,notice,report,calls,dismiss,errors} = await openOffice(page, true, {}, many);
  const search = panel.getByRole('textbox', { name: '搜索项目' }), filter = button('只看需要处理的项目'), rows = panel.locator('.office-list > li');
  await network('occupied', { holder: { computer: 'Studio', product: 'vscode' } });
  await report(2, { presence: { main: 'waiting', parallel: 'waiting' } }); await report(3, { presence: { main: 'online', parallel: 'unready' } });
  await account.click(); await expect(rows).toHaveCount(7);
  // The name of an application is shown as the controller's own record, and only a granted folder says what a phone can use.
  await expect(row(home)).toContainText('由另一应用管理 · VS Code 扩展 · Studio'); await expect(row(home)).toContainText('待确认'); await expect(row(home).getByRole('switch')).toHaveCount(0);
  await expect(row(other)).toContainText('主工作区 在线 · 并行任务区 在线'); await expect(row(long)).toContainText('主工作区 等待同步 · 并行任务区 等待同步');
  await expect(row('/demo/notes')).toContainText('主工作区 在线 · 并行任务区 未就绪'); await expect(row('/demo/api')).toHaveText('api/demo/api未授权');
  for (const [path, state] of [['/demo/tools','待核对'],['/demo/last-year','已关闭']] as const) { await expect(row(path)).toContainText(state); await expect(row(path).getByRole('switch')).toHaveCount(0); }
  await expect(panel).toContainText('3 个已授权 · 2 个在线 · 1 个待处理'); await fits(page); await page.locator('.panel-dialog').screenshot({path:info.outputPath('list.png')});
  // Searching and filtering only narrow the list. The first Escape empties the search and leaves the window open.
  await search.fill('MULTILINGUAL'); await expect(rows).toHaveCount(1); await expect(row(long)).toBeVisible();
  await search.fill('不存在'); await expect(panel).toContainText('没有匹配的项目'); await page.keyboard.press('Escape'); await expect(search).toHaveValue(''); await expect(search).toBeFocused(); await expect(rows).toHaveCount(7);
  await filter.click(); await expect(filter).toHaveAttribute('aria-pressed', 'true'); await expect(rows).toHaveCount(1); await expect(row(home)).toBeVisible();
  await search.fill('api'); await expect(panel).toContainText('没有匹配的项目'); await panel.getByRole('button', { name: '清空搜索' }).click(); await expect(search).toBeFocused();
  // The other app released the folder while the filter was on. The list says so instead of turning empty without a word.
  await network('normal'); await button('刷新').click(); await expect(panel).toContainText('没有需要处理的项目'); await filter.click(); await expect(filter).toHaveCount(0); await expect(rows).toHaveCount(7);
  await expect(row(home).getByRole('switch')).toHaveAttribute('aria-checked', 'false');
  // The computer went offline. What was allowed stays, but no folder is called usable.
  await notice({ remote: 'recovering' }); await expect(row(other)).toContainText('主工作区 离线 · 并行任务区 离线'); await expect(row(other)).toContainText('已授权'); await expect(panel).toContainText('3 个已授权 · 0 个在线 · 0 个待处理');
  await notice({ remote: 'online' }); await row(long).getByRole('button').click();
  await expect(panel.locator('.office-phone')).toHaveText('手机可用状态主工作区等待同步并行任务区等待同步'); await expect(panel).toContainText(long); await fits(page);
  await report(2, { presence: { main: 'online', parallel: 'unready' } }); await expect(panel.locator('.office-phone')).toHaveText('手机可用状态主工作区在线并行任务区未就绪'); await button('全部远程项目').click();
  await row('/demo/last-year').getByRole('button').click(); await expect(panel).toContainText('请先打开一个本地项目。'); await expect(panel.locator('.settings-actions button')).toHaveText(['刷新']); await button('全部远程项目').click();
  // Signing out hides what belongs to the account. The folders themselves are local, and so are their paths.
  await button('退出登录').click(); await expect(panel).toContainText('登录后在这里管理本机的所有项目。'); await expect(rows).toHaveCount(7); await expect(panel.getByRole('switch')).toHaveCount(0);
  await expect(row(other)).toHaveText(`other/site${other}`); await dismiss(); expect(await calls()).toEqual(['logout']); expect(errors).toEqual([]);
});

test('Office: a result that cannot be delivered is explained, and each confirmation ends only what it lists', async ({page},info) => {
  const {panel,account,top,button,row,network,report,calls,dismiss,errors} = await openOffice(page, true, {}, many);
  const results = panel.locator('.office-results'), alert = panel.getByRole('alert'), end = (area: string) => panel.getByRole('button', { name: `结束补报 · ${area}`, exact: true });
  const waiting: Deliveries = { waiting: 3, issues: [issue('main', 'identity', 'undeliverable', 23, true), issue('parallel', 'otherAccount', 'needsReview', 2)] };
  await account.click(); await expect(results).toHaveCount(0); await report(1, { deliveries: { waiting: 4, issues: [] } });
  await expect(row(other)).not.toContainText('条结果待处理'); // What the connection sends by itself asks nobody.
  await report(1, { deliveries: waiting }); await expect(row(other)).toContainText('25 条结果待处理'); await expect(panel).toContainText('3 个已授权 · 3 个在线 · 1 个待处理');
  await row(other).getByRole('button').click(); await expect(results.locator('[data-cause]')).toHaveCount(2);
  await expect(results.locator('[data-cause=identity]')).toContainText('主工作区 · 23 条无法送达'); await expect(results).toContainText('原来的登记不再有效'); await expect(results).toContainText('连接后自动发送：3 条。');
  await fits(page); await page.locator('.panel-dialog').screenshot({path:info.outputPath('results.png')});
  // The question lists what it covers, and says how many of the same kind it leaves for another confirmation.
  await end('主工作区').click(); await expect(panel.locator('.office-affected li')).toHaveCount(20); await expect(panel.locator('.office-affected li').first()).toHaveText(/^任务已完成 · 2026\/12\/24 \S+ 00000000-0000-4000-8000-main000$/);
  await expect(panel.locator('.office-affected li').nth(1)).toContainText('任务失败'); await expect(panel).toContainText('其余 3 条需再次确认'); await expect(panel).toContainText('也不能恢复补报'); await fits(page);
  await page.locator('.panel-dialog').screenshot({path:info.outputPath('ending.png')}); await button('取消').click(); await expect(results).toContainText('23 条'); expect(await calls()).toEqual([]);
  // A disk that cannot save the decision has not made it. The question stays open for another try.
  await end('主工作区').click(); await network('full'); await button('结束补报').click(); await expect(alert).toHaveText('未能保存，结果仍在等待。请检查磁盘空间后重试。');
  await expect(panel.locator('.office-affected li')).toHaveCount(20); await network('normal'); await button('结束补报').click();
  await expect(alert).toHaveCount(0); await expect(results.locator('[data-cause=identity]')).toContainText('3 条'); await expect(results.locator('[data-cause=otherAccount]')).toContainText('2 条');
  await end('主工作区').click(); await expect(panel.locator('.office-affected li')).toHaveCount(3); await button('结束补报').click(); await expect(results.locator('[data-cause]')).toHaveCount(1);
  // Another account's results are only counted. One of them was delivered under the question, so none is ended.
  await end('并行任务区').click(); await expect(panel).toContainText('无法确认由当前账号发起，只显示数量。'); await expect(panel.locator('.office-affected li')).toHaveCount(0);
  await report(1, { deliveries: { waiting: 0, issues: [{ ...waiting.issues[1]!, count: 1, records: waiting.issues[1]!.records.slice(1) }] } }); await button('结束补报').click();
  await expect(alert).toHaveText('情况已变化，请按最新内容重新确认。'); await expect(results.locator('[data-cause=otherAccount]')).toContainText('1 条'); await expect(end('并行任务区')).toBeEnabled();
  await end('并行任务区').click(); await expect(alert).toHaveCount(0); await network('lost'); await button('结束补报').click(); await expect(alert).toContainText('未收到确认'); // Nothing is sent again by itself.
  await network('normal'); await end('并行任务区').click(); await button('结束补报').click(); await expect(results).toHaveCount(0); await dismiss(2);
  expect(await calls()).toEqual(['retire','retire','retire','retire','retire','retire']);
  // Without an account the results stay visible, because they are saved on this computer.
  await report(0, { deliveries: { waiting: 0, issues: [issue('main', 'signedOut', 'needsReview', 1)] } }); await account.click(); await button('退出登录').click();
  await expect(row(home)).toContainText('1 条结果待处理'); await dismiss(); await top.click(); await expect(results).toContainText('登录发起任务的账号后才能发送'); await expect(end('主工作区')).toBeEnabled(); await dismiss();
  expect(errors).toEqual([]);
});

for (const [index, language] of Object.keys(languages).entries()) {
  test(`Office: both pages and their questions fit every width (${language})`, async ({page},info) => {
    const theme = index % 2 ? 'dark' : 'light', {panel,account,row,network,report,notice,errors} = await openOffice(page, true, { language, theme }, many);
    const t = translator(language as keyof typeof languages), shot = (name: string) => page.locator('.panel-dialog').screenshot({path:info.outputPath(`${name}.png`)});
    const widths = [[1140, 800], [460, 700], [320, 640]] as const;
    await network('occupied', { holder: { computer: 'Büro-Rechner-mit-einem-sehr-langen-Namen-0123456789', product: 'vscode' } });
    await report(2, { presence: { main: 'waiting', parallel: 'unready' } });
    await report(1, { deliveries: { waiting: 3, issues: [issue('main', 'target', 'undeliverable', 2, true), issue('parallel', 'revoked', 'needsReview', 21, true), issue('main', 'unregistered', 'temporarilyUnavailable', 1), issue('parallel', 'unproven', 'needsReview', 1)] } });
    await account.click(); await expect(row(home)).toContainText('Büro-Rechner'); await notice({ remote: 'unproven' }); await notice({ remote: 'online' });
    for (const [width, height] of widths) { await page.setViewportSize({ width, height }); await fits(page); await shot(`overview-${width}`); }
    await expect(row(long).getByRole('switch')).toHaveAccessibleName(t('远程操作 {name}', { name: 'portal' }));
    await row(long).getByRole('button').hover(); await row(long).getByRole('button').click();
    await expect(panel.locator('.office-phone')).toContainText(t('等待同步')); await shot('batch-reference');
    await report(2, { presence: { main: 'tooLarge', parallel: 'tooLarge' } });
    await expect(panel.locator('.office-phone')).toContainText(t('登记信息过大'));
    for (const [width, height] of widths) { await page.setViewportSize({ width, height }); await fits(page); await shot(`batch-${width}`); }
    await panel.locator('.go-back').click(); await expect(row(long)).toContainText(t('登记信息过大')); await fits(page);
    await page.locator('.panel-dialog').evaluate(el => el.scrollTo(0, el.scrollHeight)); await shot('overview-end');
    await row(home).getByRole('button').click(); await expect(panel).toContainText('Büro-Rechner'); await fits(page); await shot('held');
    await panel.locator('.go-back').click(); await row(other).getByRole('button').click(); await expect(panel.locator('.office-results > [data-cause]')).toHaveCount(4);
    for (const [width, height] of widths) { await page.setViewportSize({ width, height }); await fits(page); await shot(`folder-${width}`); }
    await panel.locator('.office-results').scrollIntoViewIfNeeded(); await fits(page); await shot('results');
    await panel.locator('[data-cause=target] button').click(); await expect(panel.locator('.office-affected li')).toHaveCount(2); await fits(page); await shot('ending');
    await page.keyboard.press('Escape'); await panel.locator('[data-cause=revoked] button').click(); await expect(panel.locator('.office-affected li')).toHaveCount(20); await fits(page); await page.keyboard.press('Escape');
    await panel.locator('[data-step=revoke]').click(); await fits(page); await shot('revoke'); await page.keyboard.press('Escape');
    await panel.locator('.go-back').click(); await row('/demo/api').getByRole('switch').click(); await fits(page); await shot('authorize');
    expect(errors).toEqual([]);
  });
}
