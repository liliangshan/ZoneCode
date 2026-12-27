import { expect, test } from '@playwright/test';
import type { Holder, RemoteState } from '../../src/bridge/office';
import { address, fits, openOffice, type Facts } from './officeDesktop';

/** A known computer label is evidence of registration, not evidence that a particular product is the owner. */
test('Office: an occupied directory is read-only and a partial grant requires explicit completion', async ({page},info) => {
  const {panel,top,button,network,calls,dismiss,errors} = await openOffice(page,true);
  await network('occupied'); await page.setViewportSize({width:320,height:640}); await top.click();
  await expect(panel.getByRole('alert')).toContainText('Studio-原登记电脑');
  await expect(panel.getByRole('alert')).toContainText('未接管'); await expect(panel).toContainText('无法确认归属');
  for (const name of ['连接手机','补齐并行区','解除授权','旧应用无法升级','同一台电脑','另一台电脑']) await expect(button(name)).toHaveCount(0);
  await fits(page); await button('刷新').hover();
  if (info.project.name === 'webkit') await page.screenshot({path:info.outputPath('occupied.png')});
  await network('partial');await button('刷新').click();await expect(panel).toContainText('仅主区已登记');
  await expect(panel.locator('.office-phone')).toHaveText('手机可用状态主工作区在线并行任务区未登记');
  await button('补齐并行区').click(); await expect(panel).toContainText('沿用原目录授权');
  await expect(panel.locator('input')).toHaveCount(0);await button('取消').click(); // Leaving a question keeps the page.
  await expect(button('补齐并行区')).toBeFocused(); expect(await calls()).toEqual([]);
  await button('补齐并行区').click();await button('确认授权').click();
  await expect(panel).toContainText('已授权');await expect(panel.locator('.office-phone')).toHaveText('手机可用状态主工作区在线并行任务区在线');await dismiss();
  expect(await calls()).toEqual(['authorize']);expect(errors).toEqual([]);
});

test('Office: explicit login, cancellation, status across four openers, offline and logout', async ({page},info) => {
  const {input,panel,account,top,shortcut,gear,calls,network,button,dismiss,settings,errors} = await openOffice(page);
  await expect(account).toHaveAccessibleName('远程办公');
  // Without an account, both pages offer to sign in and nothing else. A question that is left sends nothing.
  await account.click();await expect(panel).toContainText('未登录');await expect(panel.locator('input')).toHaveCount(0);
  await expect(panel.locator('.settings-actions button')).toHaveText(['登录']);await expect(panel.getByRole('switch')).toHaveCount(0);
  await button('登录').click();await panel.getByLabel('邮箱').fill(address);await button('取消').click();
  await expect(button('登录')).toBeFocused();await expect(panel.locator('input')).toHaveCount(0);await dismiss();expect(await calls()).toEqual([]);
  await top.click();await button('连接手机').click();
  await panel.getByLabel('访问线路').selectOption('global');await panel.getByLabel('邮箱').fill(address);
  await panel.getByLabel('密码').fill('fixture-only');await button('登录').click();
  await expect(account).toHaveAccessibleName(address);await expect(button('确认授权')).toBeVisible();
  await expect(panel.locator('input[type=password]')).toHaveCount(0);
  await button('取消').click();await expect(button('连接手机')).toBeFocused();await dismiss();
  expect(await calls()).toEqual(['login']);
  await account.hover();const tooltip = account.getByRole('tooltip');await expect(tooltip).toHaveText(address);
  await expect(tooltip).toBeInViewport({ratio:1});await expect(gear).toBeInViewport({ratio:1});
  expect(await account.locator('.truncate').evaluate(el => el.scrollWidth > el.clientWidth && getComputedStyle(el).textOverflow === 'ellipsis')).toBe(true);
  await page.mouse.move(500,300);await gear.focus();await expect(tooltip).toBeHidden();
  if (info.project.name === 'webkit') await account.focus(); else await page.keyboard.press('Shift+Tab');
  await expect(account).toBeFocused();await expect(tooltip).toBeVisible();
  if (info.project.name === 'chromium') await page.screenshot({path:info.outputPath('email.png'),clip:{x:0,y:580,width:334,height:220}});
  await shortcut.click();await button('连接手机').click();await panel.getByLabel('电脑名称').fill('工作电脑');
  await button('确认授权').click();await expect(panel).toContainText('已授权');await dismiss();
  const expected = await calls();expect(expected).toEqual(['login','authorize']);
  // The entries of the window speak of this computer, those of a conversation of its folder. Each pair shows the same page.
  for (const [openers, view] of [[[account, null], 'device'], [[top, shortcut], 'project']] as const) {
    let summary = '';
    for (const opener of openers) {
      if (opener) await opener.click(); else await settings();
      await expect(panel).toHaveAttribute('data-view', view);await expect(panel).toContainText('工作电脑 · 在线');
      await expect(panel).toContainText('已授权');await expect(panel).toContainText(address);
      if (view === 'project') await expect(panel.locator('.office-local').last()).toHaveText('本地任务主工作区空闲并行任务区运行中');
      else await expect(panel).toContainText('1 个已授权 · 1 个在线 · 0 个待处理');
      const value = await panel.innerText(); if (summary) expect(value).toBe(summary);summary = value;
      if (!opener && info.project.name === 'chromium') await page.locator('.settings-dialog').screenshot({path:info.outputPath('settings.png')});
      await dismiss();
    }
  }
  expect(await calls()).toEqual(expected);
  await top.click();await network('offline');await button('刷新').click();
  await expect(panel.getByRole('alert')).toHaveCount(1);await expect(panel).toContainText('远程状态暂不可用');
  await expect(panel).toContainText('工作电脑 · 在线'); // The list could not be read. That says nothing about the connection.
  await expect(panel.locator('.office-local').last()).toContainText('运行中');await expect(account).toHaveAccessibleName(address);
  await expect(button('解除授权')).toBeDisabled();
  if (info.project.name === 'chromium') await page.locator('.panel-dialog').screenshot({path:info.outputPath('offline.png')});
  // The same if not even the native side answers.
  await network('normal');await button('刷新').click();await expect(button('解除授权')).toBeEnabled();
  await network('lost');await button('刷新').click();await expect(panel.getByRole('alert')).toContainText('远程状态暂不可用');await expect(button('解除授权')).toBeDisabled();
  await network('normal');await page.evaluate(() => window.dispatchEvent(new Event('online')));
  await button('解除授权').click();await button('取消').click();await expect(button('解除授权')).toBeFocused();
  await button('解除授权').click();await button('确认解除').click();await expect(panel).toContainText('未授权');
  // Signing out ends every folder of this computer, so only its own page offers it.
  await expect(button('退出登录')).toHaveCount(0);await button('全部远程项目').click();
  await button('退出登录').click();await expect(account).toHaveAccessibleName('远程办公');await expect(panel).toContainText('未登录');
  await dismiss();await expect(input).toHaveValue('保留这条本地草稿');expect(await calls()).toEqual(['login','authorize','revoke','logout']);expect(errors).toEqual([]);
});

test('Office: restored account, narrow controls, project switch and lost consent response', async ({page},info) => {
  const {panel,account,top,gear,button,network,calls,dismiss,errors} = await openOffice(page,true);
  await page.setViewportSize({width:320,height:640});await expect(top).toBeInViewport({ratio:1});
  await top.click();await button('连接手机').click();await panel.getByLabel('电脑名称').fill('工作电脑');
  await expect(panel).toContainText(address);await fits(page);
  await button('确认授权').hover();await expect(button('确认授权')).toBeInViewport({ratio:1});
  if (info.project.name === 'webkit') await page.screenshot({path:info.outputPath('narrow.png')});
  await network('lost');await button('确认授权').click();await expect(panel.getByRole('alert')).toContainText('未自动重试');
  await expect(button('确认授权')).toHaveCount(0);await dismiss();
  await page.getByRole('button',{name:'展开左栏'}).click();await account.hover();await expect(account.getByRole('tooltip')).toBeInViewport({ratio:1});
  await gear.click();await expect(page.locator('[data-menu=settings]')).toBeVisible();await page.keyboard.press('Escape');
  await page.locator('[data-area=main]').nth(1).click();await network('normal');await top.click();await button('刷新').click();
  await expect(panel).toContainText('/demo/other/site');await expect(panel).toContainText('未授权');await expect(panel).toContainText(address);
  expect(await calls()).toEqual(['authorize']);expect(errors).toEqual([]);
});

test('Office: the page follows the native connection, and only the user ends or resumes it', async ({page},info) => {
  const {input,panel,account,top,network,hold,release,notice,calls,button,dismiss,settings,errors} = await openOffice(page,true);
  const alert = panel.getByRole('alert'), counts = () => page.evaluate(() => { const { wakes, watchers } = Reflect.get(window,'officeNetwork'); return [wakes, watchers]; });
  await network('partial'); await account.click(); await expect(panel).toContainText('工作电脑 · 在线');
  // The page subscribed once and asked for nothing. Each change arrives by itself.
  for (const [remote, label] of [['recovering','正在恢复'],['connecting','正在连接'],['online','在线']] as const) {
    await notice({ remote }); await expect(panel).toContainText(`工作电脑 · ${label}`);
  }
  expect(await calls()).toEqual([]); expect(await counts()).toEqual([0, 1]);
  // The switch looks like the panel's other buttons, at rest and under the pointer.
  const surface = (name: string) => button(name).evaluate(el => { const s = getComputedStyle(el); return [s.backgroundColor, s.color, s.borderColor, s.fontSize]; });
  await page.mouse.move(0, 0); expect(await surface('断开')).toEqual(await surface('退出登录'));
  await button('退出登录').hover(); const hovered = await surface('退出登录');
  await button('断开').hover(); expect(await surface('断开')).toEqual(hovered);
  await page.screenshot({path:info.outputPath('online.png')});
  await button('断开').click(); await expect(panel).toContainText('工作电脑 · 已断开'); await expect(panel).toContainText('不会自动连接');
  await expect(button('断开')).toHaveCount(0); await page.mouse.move(0, 0); await page.screenshot({path:info.outputPath('paused.png')});
  // A returning network and a manual look are signals for the native side. Neither resumes the connection.
  await page.evaluate(() => window.dispatchEvent(new Event('online'))); await button('刷新').click();
  await expect.poll(counts).toEqual([2, 1]);
  await expect(panel).toContainText('已断开'); expect(await calls()).toEqual(['disconnect']);
  // A choice that could not be saved was not made. The message stays while the connection goes on changing.
  await network('full'); await button('重新连接').click(); await expect(alert).toContainText('未能保存');
  await notice({ remote: 'paused' }); await expect(alert).toContainText('未能保存');
  // The connection may open before the reply arrives. The older reply does not take that back.
  await network('normal'); await hold('connect'); await button('重新连接').click(); await expect(page.locator('.remote-office[aria-busy=true]')).toHaveCount(1);
  await notice({ remote: 'online' }); await expect(panel).toContainText('工作电脑 · 在线');
  await release(); await expect(page.locator('.remote-office[aria-busy=false]')).toHaveCount(1);
  await expect(panel).toContainText('工作电脑 · 在线'); await expect(button('断开')).toBeEnabled(); await expect(alert).toHaveCount(0);
  // One folder's page can bring the connection back, but does not end it for the others.
  await dismiss(); await top.click();
  await expect(panel).toContainText('工作电脑 · 在线'); await expect(button('断开')).toHaveCount(0);
  await notice({ remote: 'paused' }); await button('重新连接').click(); await expect(panel).toContainText('正在连接'); await notice({ remote: 'online' });
  await dismiss(); await settings(); await expect(button('断开')).toBeVisible();
  await page.locator('.settings-dialog').screenshot({path:info.outputPath('settings-connection.png')}); await dismiss(); await top.click();
  // The controller ended the login. The page says so without asking, and nothing local is lost.
  await notice({ email: null, route: null, expiresAt: null, computer: null, remote: 'disconnected', grants: {}, problem: 'expired' });
  await expect(alert).toHaveText('登录已失效，请重新连接手机。'); await expect(panel).toContainText('未登录'); await expect(account).toHaveAccessibleName('远程办公');
  await expect(button('断开')).toHaveCount(0); await expect(button('重新连接')).toHaveCount(0);
  await dismiss(); await expect(input).toHaveValue('保留这条本地草稿');
  expect(await calls()).toEqual(['disconnect','connect','connect','connect']); expect(errors).toEqual([]);
});

/** What each state offers. `null` means that trying again would prove nothing. */
const offers: [RemoteState, 'connect' | 'disconnect' | null][] = [['connecting','disconnect'],['recovering','disconnect'],['paused','connect'],
  ['inUse','connect'],['unsupported','connect'],['outdated','connect'],['refused','connect'],['unproven',null],['disconnected',null]];
for (const [language, theme] of [['zh-cn','light'],['en','dark'],['zh-tw','light'],['ja','dark'],['ko','light'],['fr','light'],['de','dark']] as const) {
  test(`Office: every state of the connection fits a narrow window (${language}, ${theme})`, async ({page},info) => {
    const {panel,top,network,notice,calls,errors} = await openOffice(page,true,{language,theme});
    await page.setViewportSize({width:320,height:640}); await network('partial'); await top.click();
    await expect(panel).toContainText('工作电脑'); await notice({ computer: 'Büro-Rechner-mit-einem-sehr-langen-Namen-0123456789' });
    await panel.locator('.go-back').click(); await expect(panel).toHaveAttribute('data-view', 'device');
    const row = panel.locator('.office-summary > div').nth(2), change = row.locator('button'), seen = new Set<string>();
    for (const [remote, offer] of offers) {
      await notice({ remote }); await expect(change).toHaveCount(offer ? 1 : 0); await fits(page);
      seen.add(await row.innerText());
      if (offer) await expect(change).toBeInViewport({ratio:1});
      if (['inUse','unproven'].includes(remote)) await page.locator('.panel-dialog').screenshot({path:info.outputPath(`${remote}.png`)});
    }
    expect(seen.size).toBe(offers.length); // No two states look the same.
    await notice({ remote: 'paused' }); await change.click(); await expect.poll(calls).toContain('connect');
    await notice({ remote: 'online' }); await change.click(); await expect.poll(calls).toContain('disconnect'); expect(errors).toEqual([]);
  });
}

const studio: Holder = { computerId: 'studio', computer: 'Studio-原登记电脑-01234567890123456789', relation: 'undecided', online: true, canPair: false,
  managed: false, product: '', workspacePath: 'file:///demo/%E6%97%A7%E9%A1%B9%E7%9B%AE%20(1)/site' };
const older: Facts = { mode: 'upgradeRequired', minimumVersion: '3.2.167', recoveryAvailable: true, actions: ['other'], holders: [studio] };
const extension: Holder = { ...studio, canPair: true, product: 'vscode' };
const paired: Facts = { ...older, mode: 'pair', minimumVersion: null, recoveryAvailable: false, holders: [extension] };
const switchable: Facts = { ...paired, mode: 'transfer', actions: ['transfer'], holders: [{ ...extension, relation: 'same' }] };

test('Office: an older app is updated first, then related, corrected and granted separately', async ({page},info) => {
  const {panel,top,button,row,network,facts,calls,dismiss,settings,errors} = await openOffice(page,true);
  const alert = panel.getByRole('alert'), password = panel.getByLabel('密码');
  await network('occupied'); await facts(older); await top.click();
  await button('查看占用情况').click();
  await expect(panel).toContainText('不更改授权'); await button('取消').click();
  await expect(panel).toContainText('未接管'); // Cancelling a question keeps the panel and sends nothing.
  expect(await calls()).toEqual([]);
  await button('查看占用情况').click(); await panel.getByLabel('电脑名称').fill('工作电脑'); await button('继续').click();
  await expect(panel).toContainText('3.2.167'); await expect(panel).toContainText('旧版应用'); await expect(panel).toContainText('/demo/旧项目 (1)/site');
  await expect(alert).toHaveCount(0); await expect(button('同一台电脑')).toHaveCount(0); await expect(button('连接手机')).toHaveCount(0); await fits(page);
  // The small answers use the same resting and hover surfaces as the panel's other buttons.
  const surface = (name: string) => button(name).evaluate(el => { const s = getComputedStyle(el); return [s.backgroundColor, s.color, s.borderColor]; });
  await page.mouse.move(0, 0); expect(await surface('另一台电脑')).toEqual(await surface('旧应用无法升级'));
  await button('旧应用无法升级').hover(); const hovered = await surface('旧应用无法升级');
  await button('另一台电脑').hover(); expect(await surface('另一台电脑')).toEqual(hovered);
  await page.screenshot({path:info.outputPath('upgrade.png')});

  // Only an app which proves itself can be confirmed as the same computer. The password stays out of the page state.
  await facts(paired); await button('升级后重新检查').click();
  await expect(panel).toContainText('VS Code 扩展'); await expect(button('旧应用无法升级')).toHaveCount(0);
  await button('同一台电脑').click(); await expect(panel).toContainText('目录不会自动转移'); await button('取消').click();
  await button('同一台电脑').click(); await password.fill('wrong'); await button('确认').click();
  await expect(alert).toHaveText('密码不正确，未作更改。'); await expect(password).toHaveValue('');
  await password.fill('fixture-only'); await button('确认').click();
  // The link moves nothing. Switching is offered as a separate step.
  await expect(panel).toContainText('已确认为同一台电脑'); await expect(panel).toContainText('可以切换到 ZoneCode'); await expect(panel).toContainText('待确认');
  // The settings page leads to the same open question.
  await dismiss(); await settings(); await expect(panel).toContainText('1 个待处理'); await row('/demo/local/site').getByRole('button').click();
  await expect(panel).toContainText('已确认为同一台电脑');
  await page.locator('.settings-dialog').screenshot({path:info.outputPath('settings-review.png')}); await dismiss(2); await top.click();
  await expect(password).toHaveCount(0); await expect(button('连接手机')).toHaveCount(0);

  // A wrong answer is corrected with everything it affects on screen, and can be taken back later.
  await facts(paired, { affected: [{ computer: studio.computer, workspacePath: 'file:///demo/shared/one' }, { computer: '工作电脑', workspacePath: 'file:///C%3A/demo/two' }] });
  await button('更正').click(); await expect(panel.locator('.office-affected li')).toHaveCount(2);
  await expect(panel).toContainText('C:/demo/two'); await fits(page); await page.screenshot({path:info.outputPath('affected.png')});
  await password.fill('fixture-only'); await button('确认').click();
  await expect(panel).toContainText('未授权'); await button('连接手机').click(); await button('确认授权').click(); await expect(panel).toContainText('已授权');
  await button('全部远程项目').click(); await expect(panel.locator('.office-others')).toContainText('Studio'); await fits(page);
  await page.screenshot({path:info.outputPath('others.png')});
  await panel.getByRole('button',{name:/^更正 /}).click(); await expect(panel).toContainText('就是这台电脑'); await button('取消').click();
  // Both apps hold the folder by now. The page names it and saves nothing until one of them has released it.
  await facts(paired, { shared: [{ computer: studio.computer, workspacePath: studio.workspacePath }] });
  await panel.getByRole('button',{name:/^更正 /}).click(); await expect(panel).toContainText('请先在其中一个应用解除授权');
  await expect(panel.locator('.office-affected li')).toHaveText(/旧项目 \(1\)/); await expect(password).toHaveCount(0); await expect(panel.locator('form button')).toHaveText(['取消']);
  await fits(page); await page.screenshot({path:info.outputPath('shared.png')}); await button('取消').click(); await dismiss();
  expect(await calls()).toEqual(['inspect','inspect','answer','answer','relate','relate','answer','relate','authorize','answer','answer']);
  expect(errors).toEqual([]);
});

test('Office: a takeover suspends first, needs its own acceptance and is looked up after a lost reply', async ({page},info) => {
  const {panel,top,button,network,facts,calls,errors} = await openOffice(page,true);
  const password = panel.getByLabel('密码'), accept = panel.getByRole('checkbox');
  await network('occupied'); await facts(older); await page.setViewportSize({width:320,height:640}); await top.click();
  await button('查看占用情况').click(); await panel.getByLabel('电脑名称').fill('工作电脑'); await button('继续').click();
  await fits(page); await button('旧应用无法升级').click();
  await expect(panel).toContainText('现在不更改授权'); await fits(page);
  await password.fill('wrong'); await button('暂停并核对').click(); await expect(panel.getByRole('alert')).toContainText('密码不正确');
  await password.fill('fixture-only'); await button('暂停并核对').click();
  await expect(panel.locator('.office-tasks > div')).toHaveCount(2); await expect(panel.locator('.office-tasks')).toContainText('队列未知');
  await expect(panel).toContainText('18:05'); await expect(button('由 ZoneCode 接管')).toBeDisabled(); await fits(page);
  await button('由 ZoneCode 接管').scrollIntoViewIfNeeded(); await expect(accept).toBeInViewport({ratio:1});
  await page.screenshot({path:info.outputPath('takeover-narrow.png')});
  await button('取消接管').click(); await expect(button('旧应用无法升级')).toBeVisible(); await expect(button('由 ZoneCode 接管')).toHaveCount(0);

  await button('旧应用无法升级').click(); await password.fill('fixture-only'); await button('暂停并核对').click();
  // The old app was updated while the user was deciding: the takeover is no longer offered, only its cancellation.
  await expect(accept).not.toBeChecked(); await accept.check(); await network('upgraded'); await button('由 ZoneCode 接管').click();
  await expect(panel.getByRole('alert')).toContainText('情况已变化'); await expect(panel).toContainText('登记情况已变化');
  await expect(button('由 ZoneCode 接管')).toHaveCount(0); await fits(page); await button('取消接管').click();
  await network('occupied'); await button('重新检查').click(); await expect(button('旧应用无法升级')).toBeVisible();

  await button('旧应用无法升级').click(); await password.fill('fixture-only'); await button('暂停并核对').click();
  await expect(accept).not.toBeChecked(); await accept.check(); await network('silent'); await button('由 ZoneCode 接管').click();
  await expect(panel.getByRole('alert')).toHaveText('未收到接管结果。请查询，不会重复提交。');
  await expect(button('由 ZoneCode 接管')).toHaveCount(0); await fits(page);
  await page.screenshot({path:info.outputPath('lost-reply.png')});
  await button('查询结果').click(); await expect(panel).toContainText('已授权');
  expect(await calls()).toEqual(['inspect','takeover begin','takeover begin','takeover cancel',
    'takeover begin','takeover confirm','takeover cancel','inspect','takeover begin','takeover confirm','takeover check']);
  expect(errors).toEqual([]);
});

test('Office: a folder is switched from another app on this computer only when nothing is left behind', async ({page},info) => {
  const {panel,top,button,network,facts,calls,dismiss,errors} = await openOffice(page,true);
  const alert = panel.getByRole('alert'), password = panel.getByLabel('密码'), accept = panel.getByRole('checkbox');
  await network('occupied'); await facts(switchable); await top.click();
  await button('查看占用情况').click(); await panel.getByLabel('电脑名称').fill('工作电脑'); await button('继续').click();
  await expect(panel).toContainText('VS Code 扩展'); await expect(panel).toContainText('可以切换到 ZoneCode');
  await expect(panel.locator('.office-tasks')).toHaveCount(0); await expect(button('强制接管')).toHaveCount(0); await fits(page);
  await expect(panel.locator('button.filled')).toHaveText('切换到 ZoneCode'); await page.screenshot({path:info.outputPath('switch.png')});
  // The question says what moves and what does not. It needs no password, and leaving it sends nothing.
  await button('切换到 ZoneCode').click(); await expect(panel).toContainText('原应用将不再接收远程任务'); await expect(panel).toContainText('不会迁移');
  await expect(password).toHaveCount(0); await fits(page); await page.screenshot({path:info.outputPath('switch-confirm.png')});
  await button('取消').click(); await expect(button('切换到 ZoneCode')).toBeVisible();
  await button('切换到 ZoneCode').click(); await dismiss(2); await top.click(); await expect(button('确认切换')).toHaveCount(0);
  expect(await calls()).toEqual(['inspect']);

  // The other app received work meanwhile. It keeps the folder, and the page names what is unfinished.
  await network('busy'); await button('切换到 ZoneCode').click(); await button('确认切换').click();
  await expect(alert).toContainText('情况已变化'); await expect(panel).toContainText('不能直接切换'); await expect(button('切换到 ZoneCode')).toHaveCount(0);
  await expect(panel.locator('.office-tasks > div')).toHaveText([/主工作区运行中$/, /并行任务区队列未知$/]); await fits(page);
  await expect(panel.locator('button.filled')).toHaveText('重新检查'); await page.screenshot({path:info.outputPath('busy.png')});
  await page.setViewportSize({width:320,height:640}); await fits(page); await button('重新检查').scrollIntoViewIfNeeded();
  await page.screenshot({path:info.outputPath('busy-narrow.png')}); await page.setViewportSize({width:1280,height:800});
  // Forcing it is a separate way with the password first and the risk afterwards. The other app can still finish meanwhile.
  await button('强制接管').click(); await expect(panel).toContainText('仅用于原应用无法完成或停止这些任务'); await fits(page);
  await password.fill('wrong'); await button('暂停并核对').click(); await expect(alert).toContainText('密码不正确');
  await password.fill('fixture-only'); await button('暂停并核对').click(); await expect(button('由 ZoneCode 接管')).toBeDisabled(); await fits(page);
  await expect(panel).toContainText('原应用可能仍在执行'); await page.screenshot({path:info.outputPath('forced.png')}); await button('取消接管').click();
  await network('idle'); await button('强制接管').click(); await password.fill('fixture-only'); await button('暂停并核对').click();
  await expect(accept).toHaveCount(0); await expect(panel).toContainText('没有未完成的任务'); await button('由 ZoneCode 接管').click();
  await expect(panel).toContainText('已授权'); await expect(alert).toHaveCount(0);
  await expect(panel).toContainText('电脑需保持在线。手机可查看进度和提交任务，确认和答题请在电脑上完成。'); // The grant opens the folder by itself.
  await fits(page); await page.screenshot({path:info.outputPath('granted.png')});
  expect(await calls()).toEqual(['inspect','takeover switch','takeover begin','takeover begin','takeover cancel','takeover begin','takeover confirm']);
  expect(errors).toEqual([]);
});

test('Office: a lost switch reply is looked up, and an outdated registration is replaced in place', async ({page},info) => {
  const {panel,top,button,network,facts,calls,errors} = await openOffice(page,true);
  const alert = panel.getByRole('alert');
  await network('occupied'); await facts(switchable); await top.click();
  await button('查看占用情况').click(); await panel.getByLabel('电脑名称').fill('工作电脑'); await button('继续').click();
  await network('silent'); await button('切换到 ZoneCode').click(); await button('确认切换').click();
  await expect(alert).toHaveText('未收到接管结果。请查询，不会重复提交。'); await expect(button('切换到 ZoneCode')).toHaveCount(0); await fits(page);
  await button('查询结果').click(); await expect(panel).toContainText('已授权'); await expect(alert).toHaveCount(0);
  // Only an earlier registration of this same computer is in the way, for example after the project was added again.
  await network('occupied'); await facts({ ...paired, mode: 'owned', actions: ['authorize', 'other'], holders: [] }); await button('刷新').click();
  await button('查看占用情况').click(); await expect(panel).toContainText('旧登记与当前项目不一致'); await expect(panel.locator('.office-holders')).toHaveCount(0);
  await expect(panel.locator('button.filled')).toHaveText('重新授权'); await fits(page); await page.screenshot({path:info.outputPath('outdated.png')});
  await button('重新授权').click(); await expect(panel).toContainText('一次授权覆盖两个区域'); await network('normal'); await button('确认授权').click();
  await expect(panel).toContainText('已授权');
  expect(await calls()).toEqual(['inspect','takeover switch','takeover check','inspect','authorize']);
  expect(errors).toEqual([]);
});

test('Office: a computer record taken over by another app is registered again under a new name', async ({page},info) => {
  const {panel,top,button,network,calls,dismiss,errors} = await openOffice(page,true);
  const alert = panel.getByRole('alert'), name = panel.getByLabel('电脑名称');
  await page.setViewportSize({width:320,height:640}); await top.click();
  await button('连接手机').click(); await name.fill('工作电脑'); await button('确认授权').click(); await expect(panel).toContainText('已授权');
  await network('replaced'); await button('刷新').click();
  await expect(alert).toHaveCount(1); await expect(alert).toContainText('重新登记'); await expect(alert).toContainText('本地任务不受影响');
  await expect(panel.locator('.office-local')).toContainText('运行中'); await fits(page);
  await button('刷新').click(); await expect(alert).toContainText('重新登记'); // The reason stays until a new record exists.
  await page.screenshot({path:info.outputPath('replaced.png')});
  // The old name is still taken. The typed text stays for a small correction.
  await button('连接手机').click(); await name.fill('工作电脑'); await button('确认授权').click();
  await expect(panel).toContainText('已有同名电脑，请换一个名称。'); await expect(name).toHaveValue('工作电脑'); await fits(page);
  await name.fill('工作电脑 2'); await button('确认授权').click();
  await expect(panel).toContainText('已授权'); await expect(panel).toContainText('工作电脑 2'); await expect(alert).toHaveCount(0); await dismiss();
  expect(await calls()).toEqual(['authorize','authorize','authorize']); expect(errors).toEqual([]);
});

for (const [language, theme] of [['de','dark'],['fr','light'],['ja','dark']] as const) {
  test(`Office: ownership questions fit a narrow window (${language}, ${theme})`, async ({page},info) => {
    const {panel,top,network,facts,errors} = await openOffice(page,true,{language,theme});
    await network('occupied'); await facts({ ...older, holders: [studio, { ...studio, computerId: 'laptop', computer: 'Laptop', canPair: true, online: false, product: 'zonecode' }] });
    await page.setViewportSize({width:320,height:640}); await top.click();
    const filled = panel.locator('button.filled');
    await filled.click(); await panel.locator('input[name=name]').fill('Desk'); await filled.click();
    await expect(panel.locator('.office-holders > div')).toHaveCount(2); await fits(page);
    await page.locator('.panel-dialog').screenshot({path:info.outputPath('holders.png')});
    await panel.locator('.settings-actions').last().locator('button:not(.filled)').last().click();
    await panel.locator('input[type=password]').fill('fixture-only'); await fits(page); await filled.click();
    await expect(panel.locator('.office-tasks > div')).toHaveCount(2); await fits(page);
    await page.locator('.panel-dialog').screenshot({path:info.outputPath('takeover.png')});
    // The same for a switch, its explanation and an app that is still busy.
    await panel.locator('.settings-actions').last().locator('button:not(.filled)').click();
    await facts(switchable); await filled.click(); await expect(panel.locator('.office-holders > div')).toHaveCount(1); await fits(page);
    await page.locator('.panel-dialog').screenshot({path:info.outputPath('switch.png')});
    await filled.click(); await fits(page); await page.locator('.panel-dialog').screenshot({path:info.outputPath('switch-confirm.png')});
    await network('busy'); await filled.click(); await expect(panel.locator('.office-tasks > div')).toHaveCount(2); await fits(page);
    await page.locator('.panel-dialog').screenshot({path:info.outputPath('busy.png')});
    // Nothing is left there, so the switch goes through. The page then says what the granted folder can do for now.
    await network('occupied'); await facts(switchable); await filled.click(); await expect(panel.locator('.office-tasks')).toHaveCount(0);
    await filled.click(); await filled.click(); await expect(panel.locator('.office-holders')).toHaveCount(0); await fits(page);
    await page.locator('.panel-dialog').screenshot({path:info.outputPath('granted.png')});
    expect(errors).toEqual([]);
  });
}
