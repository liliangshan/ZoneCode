import { expect, test, type Page } from '@playwright/test';
import type { OfficeAction, OfficeSnapshot } from '../../src/bridge/office';

const address = 'desk.preview.long.account.for.keyboard.and.pointer@workspace.example.invalid';

/** Mount the real shell and composer with a disposable IPC boundary. Record operation names only. */
async function openShell(page: Page, restored = false) {
  const errors: string[] = [];
  page.on('pageerror', error => errors.push(error.message));
  await page.addInitScript(({ address, restored }) => {
    if (window !== window.top) return;
    const ids = [crypto.randomUUID(), crypto.randomUUID()] as const;
    const runtimes = ids.flatMap(projectId => ['main', 'parallel'].map(chatArea => ({ projectId, chatArea,
      generation: 1, failure: null, status: chatArea === 'main' ? 'idle' : 'running', pid: 21, cwd: '/demo' })));
    const projects = ids.map((projectId, i) => ({ projectId, path: `/demo/${i ? 'other' : 'local'}/site`, displayName: 'site', state: 'open', runtimes }));
    const office: OfficeSnapshot = { revision: crypto.randomUUID(), email: restored ? address : null,
      expiresAt: restored ? Date.now() + 3600000 : null, computer: null, connection: restored ? 'unavailable' : 'disconnected', grants: {}, problem: null };
    const actions: string[] = [];
    const network = { mode: 'normal' };
    let authorized = false;
    Object.assign(window, { isTauri: true, officeCalls: actions, officeNetwork: network, __TAURI_INTERNALS__: {
      transformCallback: () => 1, unregisterCallback: () => {},
      /** Simulate independent presence, grants and account lifetime. Never make actual login requests from a browser. */
      async invoke(command: string, args: any) {
        if (command === 'list_projects') return { projects, setup: {finished: true}, office: structuredClone(office) };
        if (command === 'load_preferences') return {language: 'zh-cn',theme: 'light',size: 'normal',chatFont: 'inherit',uiFont: 'system'};
        if (command === 'list_providers') return [];
        if (command === 'runtime_states') return runtimes;
        if (command === 'load_area') return { ...args, messages: [], state: 'open', draft: { text: '', attachments: [] }, queue: {queueId: crypto.randomUUID(),version:1,paused:null,items:[]} };
        if (command !== 'office_action') throw 'unexpected';
        const action: OfficeAction = args.action;
        if (args.revision !== office.revision) throw 'stale';
        actions.push(action.kind);
        if (network.mode === 'lost') throw 'unavailable';
        if (action.kind !== 'refresh') office.revision = crypto.randomUUID();
        office.problem = null;
        if (action.kind === 'login') {
          if (action.route !== 'global' || action.email !== address || !action.password) throw 'invalid';
          office.email = action.email; office.expiresAt = Date.now() + 3600000; office.connection = 'unavailable';
        } else if (action.kind === 'logout') {
          office.email = office.expiresAt = office.computer = null; office.grants = {}; office.connection = 'disconnected';
        } else if (action.kind === 'refresh') {
          if (network.mode === 'offline') { office.connection = 'unavailable'; office.problem = 'offline'; }
          else if (office.email) {
            office.grants = { [ids[0]]: network.mode === 'occupied' ? 'conflict' : network.mode === 'partial' ? 'mainOnly' : authorized ? 'authorized' : 'unauthorized', [ids[1]]: 'unauthorized' };
            office.registeredComputers = network.mode === 'occupied' ? { [ids[0]]: 'Studio-原登记电脑-01234567890123456789' } : {};
            if (network.mode === 'partial') office.computer = '工作电脑';
            office.connection = office.computer ? 'offline' : 'disconnected';
          }
        } else if ('projectId' in action) {
          if (!office.email || action.projectId !== ids[0]) throw 'invalid';
          authorized = action.kind === 'authorize';
          if (action.kind === 'authorize') office.computer = action.name;
          office.grants[action.projectId] = authorized ? 'authorized' : 'unauthorized'; office.connection = 'offline';
        }
        return structuredClone(office);
      },
    } });
  }, { address, restored });
  await page.setViewportSize({width:1280, height:800});
  await page.goto('/');
  await page.locator('[data-area=main]').first().click();
  const chat = page.frameLocator('iframe');
  const input = chat.locator('[data-role=composer]');
  await input.fill('保留这条本地草稿');
  const panel = page.locator('.remote-office');
  const account = page.locator('.office-account');
  const top = page.locator('.remote-button');
  const shortcut = chat.locator('[data-role=remote-office-open]');
  const gear = page.locator('.gear-anchor > button');
  /** Read operation names without retaining sensitive IPC arguments. */
  const calls = () => page.evaluate(() => Reflect.get(window,'officeCalls') as string[]);
  /** Switch the fixture's transport without changing the account or runtime owner. */
  const network = (mode: string) => page.evaluate(value => { Reflect.get(window,'officeNetwork').mode = value; },mode);
  /** Match action names exactly so that sign-in cannot accidentally match sign-out. */
  const button = (name: string) => panel.getByRole('button',{name,exact:true});
  /** All modal exits must return to the same composer. */
  async function dismiss() {
    await page.keyboard.press('Escape');await expect(page.locator('dialog')).toHaveCount(0);
    await expect(input).toHaveValue('保留这条本地草稿');
  }
  /** Go through the real application settings menu rather than invoking a direct React setter. */
  async function settings() { await gear.click(); await page.locator('[data-menu=settings]').click(); }
  return { input, panel, account, top, shortcut, gear, calls, network, button, dismiss, settings, errors };
}

/** A known computer label is evidence of registration, not evidence that a particular product is the owner. */
test('Office: an occupied directory is read-only and a partial grant requires explicit completion', async ({page},info) => {
  const {panel,top,button,network,calls,dismiss,errors} = await openShell(page,true);
  await network('occupied'); await page.setViewportSize({width:320,height:640}); await top.click();
  await expect(panel.getByRole('alert')).toContainText('Studio-原登记电脑');
  await expect(panel.getByRole('alert')).toContainText('未接管');
  for (const name of ['连接手机','补齐并行区','解除授权']) await expect(button(name)).toHaveCount(0);
  expect(await panel.evaluate(el => el.scrollWidth <= el.clientWidth + 1)).toBe(true);
  await button('刷新').hover();
  if (info.project.name === 'webkit') await page.screenshot({path:info.outputPath('occupied.png')});
  await network('partial');await button('刷新').click();await expect(panel).toContainText('仅主区已登记');
  await button('补齐并行区').click(); await expect(panel).toContainText('沿用原目录授权');
  await expect(panel.locator('input')).toHaveCount(0);await button('取消').click();
  expect((await calls()).filter(op => op !== 'refresh')).toEqual([]);
  await top.click();await button('补齐并行区').click();await button('确认授权').click();
  await expect(panel).toContainText('已授权');await dismiss();
  expect((await calls()).filter(op => op !== 'refresh')).toEqual(['authorize']);expect(errors).toEqual([]);
});

test('Office: explicit login, cancellation, status across four openers, offline and logout', async ({page},info) => {
  const {input,panel,account,top,shortcut,gear,calls,network,button,dismiss,settings,errors} = await openShell(page);
  await expect(account).toHaveAccessibleName('远程办公');
  await account.click();await expect(panel).toContainText('未登录');await expect(panel.locator('input')).toHaveCount(0);
  await button('连接手机').click();await panel.getByLabel('邮箱').fill(address);await button('取消').click();
  await expect(input).toHaveValue('保留这条本地草稿');expect(await calls()).toEqual([]);
  await top.click();await button('连接手机').click();
  await panel.getByLabel('访问线路').selectOption('global');await panel.getByLabel('邮箱').fill(address);
  await panel.getByLabel('密码').fill('fixture-only');await button('登录').click();
  await expect(account).toHaveAccessibleName(address);await expect(button('确认授权')).toBeVisible();
  await expect(panel.locator('input[type=password]')).toHaveCount(0);
  await button('取消').click();await expect(input).toHaveValue('保留这条本地草稿');
  expect(await calls()).toEqual(['login','refresh']);
  await account.hover();const tooltip = account.getByRole('tooltip');await expect(tooltip).toHaveText(address);
  await expect(tooltip).toBeInViewport({ratio:1});await expect(gear).toBeInViewport({ratio:1});
  expect(await account.locator('.truncate').evaluate(el => el.scrollWidth > el.clientWidth && getComputedStyle(el).textOverflow === 'ellipsis')).toBe(true);
  await page.mouse.move(500,300);await gear.focus();await expect(tooltip).toBeHidden();
  if (info.project.name === 'webkit') await account.focus(); else await page.keyboard.press('Shift+Tab');
  await expect(account).toBeFocused();await expect(tooltip).toBeVisible();
  if (info.project.name === 'chromium') await page.screenshot({path:info.outputPath('email.png'),clip:{x:0,y:580,width:334,height:220}});
  await shortcut.click();await button('连接手机').click();await panel.getByLabel('电脑名称').fill('工作电脑');
  await button('确认授权').click();await expect(panel).toContainText('已授权');await dismiss();
  const expected = await calls();expect(expected).toEqual(['login','refresh','authorize']);
  let summary = '';
  for (const opener of [account,top,shortcut,null]) {
    if (opener) await opener.click();
    else {
      await settings();await page.locator('[data-category=general]').hover();
      if (info.project.name === 'chromium') await page.locator('.settings-dialog').screenshot({path:info.outputPath('reference.png')});
      await page.locator('[data-category=remote]').click();
    }
    await expect(panel).toContainText('工作电脑 · 离线');await expect(panel).toContainText('已授权');await expect(panel).toContainText(address);
    await expect(panel.locator('.office-local')).toContainText('主工作区空闲并行任务区运行中');
    const value = await panel.innerText(); if (summary) expect(value).toBe(summary);summary = value;
    if (!opener && info.project.name === 'chromium') await page.locator('.settings-dialog').screenshot({path:info.outputPath('settings.png')});
    await dismiss();
  }
  expect(await calls()).toEqual(expected);
  await top.click();await network('offline');await button('刷新').click();
  await expect(panel.getByRole('alert')).toHaveCount(1);await expect(panel).toContainText('远程连接不可用');
  await expect(panel.locator('.office-local')).toContainText('运行中');await expect(account).toHaveAccessibleName(address);
  await expect(button('解除授权')).toBeDisabled();
  if (info.project.name === 'chromium') await page.locator('.panel-dialog').screenshot({path:info.outputPath('offline.png')});
  await network('normal');await page.evaluate(() => window.dispatchEvent(new Event('online')));
  await button('解除授权').click();await button('取消').click();await expect(input).toHaveValue('保留这条本地草稿');
  await top.click();await button('解除授权').click();await button('确认解除').click();await expect(panel).toContainText('未授权');
  await button('退出登录').click();await expect(account).toHaveAccessibleName('远程办公');await expect(panel).toContainText('未登录');
  await dismiss();expect((await calls()).filter(op => op !== 'refresh')).toEqual(['login','authorize','revoke','logout']);expect(errors).toEqual([]);
});

test('Office: restored account, narrow controls, project switch and lost consent response', async ({page},info) => {
  const {panel,account,top,gear,button,network,calls,dismiss,errors} = await openShell(page,true);
  await page.setViewportSize({width:320,height:640});await expect(top).toBeInViewport({ratio:1});
  await top.click();await button('连接手机').click();await panel.getByLabel('电脑名称').fill('工作电脑');
  await expect(panel).toContainText(address);
  expect(await page.locator('.panel-dialog,.remote-office,.office-summary dd').evaluateAll(elements => elements.every(el=>el.scrollWidth<=el.clientWidth+1))).toBe(true);
  await button('确认授权').hover();await expect(button('确认授权')).toBeInViewport({ratio:1});
  if (info.project.name === 'webkit') await page.screenshot({path:info.outputPath('narrow.png')});
  await network('lost');await button('确认授权').click();await expect(panel.getByRole('alert')).toContainText('未自动重试');
  await expect(button('确认授权')).toHaveCount(0);await dismiss();
  await page.getByRole('button',{name:'展开左栏'}).click();await account.hover();await expect(account.getByRole('tooltip')).toBeInViewport({ratio:1});
  await gear.click();await expect(page.locator('[data-menu=settings]')).toBeVisible();await page.keyboard.press('Escape');
  await page.locator('[data-area=main]').nth(1).click();await network('normal');await top.click();await button('刷新').click();
  await expect(panel).toContainText('/demo/other/site');await expect(panel).toContainText('未授权');await expect(panel).toContainText(address);
  expect((await calls()).filter(op => op !== 'refresh')).toEqual(['authorize']);expect(errors).toEqual([]);
});
