import { expect, test, type Locator, type Page } from '@playwright/test';

/** Find the persistent launcher independently of the temporary menu item named 设置. */
function gear(page: Page) { return page.getByRole('button', { name: '设置', exact: true }); }

/** Exercise both levels of the real launcher and wait for the native modal. */
async function openSettings(page: Page) {
  await gear(page).click();
  await page.getByRole('menuitem', { name: '设置', exact: true }).click();
  const dialog = page.getByRole('dialog', { name: '设置' });
  await expect(dialog).toBeVisible();
  return dialog;
}

/** Check the actual viewport and local scroll box, not just the computed overflow property. */
async function fits(node: Locator) {
  await expect(node).toBeInViewport({ ratio: 1 });
  expect(await node.evaluate(el => el.scrollWidth - el.clientWidth)).toBeLessThanOrEqual(1);
}

/** Enter the local example and wait until its composer is mounted before editing preferences. */
async function startChat(page: Page) {
  await page.goto('/');
  await page.locator('.welcome button').click();
  await page.locator('dialog .dialog-row').first().click();
  const frame = page.frameLocator('iframe');
  await expect(frame.locator('html')).toHaveAttribute('lang', 'zh-cn');
  return frame;
}

test('settings: hover, keyboard traversal and return focus at both viewport edges', async ({ page }, info) => {
  await page.setViewportSize({ width: 1120, height: 774 });
  await page.emulateMedia({ colorScheme: 'dark' });
  await page.goto('/');
  const launcher = gear(page);
  const language = page.getByRole('menuitem', { name: '语言' });
  const theme = page.getByRole('menuitem', { name: '外观' });
  const main = page.getByRole('menu', { name: '快捷菜单' });
  const sub = page.getByRole('menu', { name: '语言' });
  const options = page.getByRole('menuitemradio');
  await launcher.click();
  await expect(main.getByRole('menuitem')).toHaveCount(5);
  await language.hover();
  await expect(options).toHaveText(['简体中文', '繁體中文', 'English', '日本語', '한국어', 'Français', 'Deutsch']);
  await fits(main); await fits(sub);
  await page.screenshot({ path: info.outputPath('menu.png') });
  await language.click();
  await expect(options.first()).toBeFocused();
  await page.keyboard.press('End');
  await expect(options.last()).toBeFocused();
  await page.keyboard.press('ArrowLeft');
  await expect(language).toBeFocused();
  await page.keyboard.press('ArrowUp');
  await expect(theme).toBeFocused();
  await page.keyboard.press('ArrowRight');
  await expect(options.last()).toBeFocused();
  await page.keyboard.press('Home'); await page.keyboard.press('Enter');
  await expect(launcher).toBeFocused();
  await expect(page.locator('html')).toHaveAttribute('data-theme', 'light');
  for (const name of ['反馈', '远程办公']) {
    await launcher.press('Enter');
    await page.getByRole('menuitem', { name }).click();
    await expect(page.getByRole('dialog', { name })).toBeVisible();
    await page.keyboard.press('Escape');
    await expect(launcher).toBeFocused();
  }
  await page.setViewportSize({ width: 320, height: 420 });
  await page.getByRole('button', { name: '展开左栏' }).click();
  await launcher.press('Enter');
  await fits(main);
  await language.click();
  await fits(sub);
  await expect(main).toBeHidden();
  await expect(options.last()).toBeInViewport({ ratio: 1 });
  await page.screenshot({ path: info.outputPath('inward.png') });
  await page.keyboard.press('Escape');
  await expect(language).toBeFocused();
  await page.keyboard.press('Escape');
  await expect(launcher).toBeFocused();
  await expect(main).toBeHidden();
  const dialog = await openSettings(page);
  await fits(dialog);
  await dialog.getByRole('button', { name: '特大' }).click();
  for (const name of ['通用', '模型供应商', 'MCP 工具', '远程办公', '浏览器', '快捷键', '数据与日志', '关于']) {
    const button = dialog.getByRole('navigation').getByRole('button', { name, exact: true });
    await button.click();
    await expect(button).toHaveAttribute('aria-current', 'page');
    await fits(dialog.getByRole('region', { name, exact: true }));
    await expect(dialog.getByRole('button', { name: '关闭设置' })).toBeInViewport({ ratio: 1 });
  }
  await page.keyboard.press('Escape');
  await expect(launcher).toBeFocused();
  await launcher.click(); await language.click();
  await page.setViewportSize({ width: 320, height: 238 });
  await fits(sub);
  await page.keyboard.press('End');
  await expect(options.last()).toBeInViewport({ ratio: 1 });
  await options.last().press('Enter');
  await expect(page.getByRole('button', { name: 'Einstellungen', exact: true })).toBeFocused();
});

test('settings: appearance, language and system preferences stay synchronized without remounting chat', async ({ page }, info) => {
  await page.setViewportSize({ width: 1120, height: 774 });
  await page.emulateMedia({ colorScheme: 'dark' });
  const chat = await startChat(page);
  const draft = chat.locator('[data-role=composer]');
  await draft.fill('真实的窗口草稿');
  await draft.evaluate((el: HTMLTextAreaElement) => { el.dataset.original = 'yes'; el.setSelectionRange(2, 5, 'backward'); });
  await gear(page).click();
  await page.getByRole('menuitem', { name: '语言' }).hover();
  await page.getByRole('menuitemradio', { name: 'Français' }).click();
  await page.getByRole('button', { name: 'Paramètres', exact: true }).click();
  await page.getByRole('menuitem', { name: 'Paramètres' }).click();
  const dialog = page.getByRole('dialog');
  const language = dialog.getByRole('combobox', { name: 'Langue' });
  await expect(language).toHaveValue('fr');
  await expect(language.locator('option')).toHaveCount(7);
  await page.screenshot({ path: info.outputPath('general.png') });
  await language.selectOption('de');
  await dialog.getByRole('button', { name: 'Hell' }).click();
  await expect(chat.locator('html')).toHaveAttribute('data-theme', 'light');
  await dialog.getByRole('button', { name: 'System' }).click();
  await expect(chat.locator('html')).toHaveAttribute('data-theme', 'dark');
  await page.emulateMedia({ colorScheme: 'light' });
  await expect(chat.locator('html')).toHaveAttribute('data-theme', 'light');
  await dialog.getByRole('button', { name: 'Dunkel' }).click();
  await dialog.getByRole('combobox', { name: 'Schrift der Oberfläche' }).selectOption('serif');
  await dialog.getByRole('combobox', { name: 'Chat-Schrift' }).selectOption('mono');
  for (const [label, size] of [['Klein', '12px'], ['Standard', '13px'], ['Groß', '15px'], ['Sehr groß', '17px']] as const) {
    await dialog.getByRole('button', { name: label, exact: true }).click();
    await expect(draft).toHaveCSS('font-size', size);
    await expect(page.locator('html')).toHaveCSS('font-size', size);
  }
  await expect(draft).toHaveCSS('font-family', /Menlo/);
  await expect(page.locator('html')).toHaveCSS('font-family', /Georgia/);
  const startup = dialog.getByRole('switch', { name: 'Bei der Anmeldung starten' });
  await expect(startup).not.toBeChecked();
  await startup.click();
  await dialog.getByRole('switch', { name: 'Freigabe ausstehend' }).click();
  await dialog.getByRole('button', { name: 'Modellanbieter' }).click();
  await dialog.getByRole('button', { name: 'Allgemein' }).click();
  await expect(startup).toBeChecked();
  await expect(dialog.getByRole('switch', { name: 'Freigabe ausstehend' })).toBeChecked();
  await expect(dialog.getByRole('switch', { name: 'Aufgabe beendet' })).not.toBeChecked();
  await expect(dialog.getByRole('switch', { name: 'Antwort ausstehend' })).not.toBeChecked();
  await page.keyboard.press('Escape');
  await expect(page.getByRole('button', { name: 'Einstellungen', exact: true })).toBeFocused();
  await page.getByRole('button', { name: 'Einstellungen', exact: true }).click();
  await page.getByRole('menuitem', { name: 'Darstellung' }).hover();
  await expect(page.getByRole('menuitemradio', { name: 'Dunkel' })).toBeChecked();
  await page.getByRole('menuitem', { name: 'Sprache' }).hover();
  await expect(page.getByRole('menuitemradio', { name: 'Deutsch' })).toBeChecked();
  await page.getByRole('menuitemradio', { name: '简体中文' }).click();
  await expect(draft).toHaveValue('真实的窗口草稿');
  await expect(draft).toHaveAttribute('data-original', 'yes');
  expect(await draft.evaluate((el: HTMLTextAreaElement) => [el.selectionStart, el.selectionEnd, el.selectionDirection])).toEqual([2, 5, 'backward']);
});

test('settings: empty catalog, manual setup, validated local entries, long names and independent area choices', async ({ page }, info) => {
  await page.emulateMedia({ colorScheme: 'dark' });
  await page.setViewportSize({ width: 1290, height: 850 });
  const chat = await startChat(page);
  const draft = chat.locator('[data-role=composer]');
  await draft.fill('不能丢失');
  const requests: string[] = [];
  page.on('request', request => { if (request.url().startsWith('http') && !request.url().startsWith('http://127.0.0.1:1421/')) requests.push(request.url()); });
  const dialog = await openSettings(page);
  await dialog.getByRole('button', { name: '模型供应商' }).click();
  const importer = dialog.getByRole('button', { name: '从 VS Code 扩展导入' });
  const first = dialog.getByRole('button', { name: '添加第一个供应商' });
  const add = dialog.getByRole('button', { name: '添加供应商', exact: true });
  const rows = dialog.locator('.provider-row');
  await expect(rows).toHaveCount(0);
  await expect(first).toBeVisible();
  await add.hover();
  await page.screenshot({ path: info.outputPath('empty.png') });
  await expect(importer).toHaveCount(0);
  await expect(dialog.locator('.provider-heading button')).toHaveCount(1);
  await first.click();
  await page.keyboard.press('Escape'); await expect(first).toBeFocused();
  await add.click();
  const name = '本地验证供应商'.repeat(12);
  await dialog.getByLabel('供应商名称').fill(name);
  await dialog.getByRole('combobox', { name: '协议' }).click();
  await dialog.getByRole('option', { name: 'openai-compatible' }).click();
  const models = dialog.getByLabel('模型 ID', { exact: true });
  await models.fill('local/one'); await models.press('Enter');
  await models.fill('local/one'); await dialog.getByRole('button', { name: '手动添加' }).click();
  await expect(dialog.getByRole('alert')).toContainText('重复');
  await expect(dialog.locator('.model-chip')).toHaveText(['local/one']);
  await models.fill('local/two'); await models.press('Enter');
  await dialog.getByRole('button', { name: '保存' }).click();
  await expect(rows).toHaveCount(1);
  await expect(rows).toHaveAttribute('title', name);
  await expect(rows).toContainText('2 个模型');
  await expect(rows).toContainText('openai-compatible');
  await rows.hover();
  await page.screenshot({ path: info.outputPath('providers.png') });
  await page.setViewportSize({ width: 320, height: 420 });
  await fits(rows);
  await page.screenshot({ path: info.outputPath('narrow-provider.png') });
  await rows.click();
  await expect(dialog).toContainText('未测试连接');
  await expect(dialog.locator('.provider-details')).not.toContainText('默认模型');
  await expect(dialog.locator('.provider-details [role=combobox]')).toHaveCount(0);
  await dialog.getByRole('button', { name: '隐藏模型' }).click();
  await dialog.getByRole('button', { name: '查看模型' }).click();
  await expect(dialog.locator('[data-model-id="local/two"]')).toBeVisible();
  await fits(dialog.locator('.settings-content'));
  await page.keyboard.press('Escape'); await expect(rows).toBeFocused();
  await page.setViewportSize({ width: 1290, height: 850 });
  await page.keyboard.press('Escape');
  await expect(draft).toHaveValue('不能丢失');
  const normal = chat.locator('[data-role=composer-normal-chip]');
  const flow = chat.locator('[data-role=composer-taskflow-chip]');
  await normal.click();
  const choices = chat.locator('[data-role=model-picker-normal-select]');
  await expect(choices.locator('option')).toHaveCount(2);
  await choices.selectOption({ index: 0 });
  await chat.locator('[data-role=model-picker-taskflow-select]').selectOption({ index: 2 });
  await expect(chat.locator('[data-role=model-picker-save]')).toHaveText('保存选择');
  await chat.locator('[data-role=model-picker-save]').click();
  await expect(normal).toContainText('local/one');
  await expect(flow).toContainText('local/two');
  await page.locator('[data-area=parallel]').click();
  await expect(chat.locator('[data-role=messages]')).toContainText('并行任务区');
  await expect(normal).toContainText('未配置模型');
  await expect(choices.locator('option')).toHaveCount(2);
  await page.locator('[data-area=main]').click();
  await expect(normal).toContainText('local/one');
  await expect(flow).toContainText('local/two');
  await expect(draft).toHaveValue('不能丢失');
  expect(requests).toEqual([]);
});

test('settings: uploads by the model ask first until the user allows them', async ({ page }, info) => {
  await page.setViewportSize({ width: 1120, height: 774 });
  await startChat(page);
  let dialog = await openSettings(page);
  await page.screenshot({ path: info.outputPath('general.png') });
  await dialog.getByRole('button', { name: '安全', exact: true }).click();
  const ask = dialog.getByRole('button', { name: '每次确认' }), allow = dialog.getByRole('button', { name: '自动允许' });
  await expect(ask).toHaveAttribute('aria-pressed', 'true');
  await expect(dialog).toContainText('项目外的文件每次都先问您');
  await page.screenshot({ path: info.outputPath('ask.png') });
  await allow.click();
  await expect(allow).toHaveAttribute('aria-pressed', 'true');
  await expect(ask).toHaveAttribute('aria-pressed', 'false');
  await expect(dialog).toContainText('AI 上传任何文件都不再询问');
  await page.keyboard.press('Escape');
  dialog = await openSettings(page);
  await dialog.getByRole('button', { name: '安全', exact: true }).click();
  await expect(allow).toHaveAttribute('aria-pressed', 'true');
  await dialog.getByRole('button', { name: '通用', exact: true }).click();
  await dialog.getByRole('button', { name: '深色', exact: true }).click();
  await dialog.locator('[data-preference=language]').selectOption('de');
  await page.locator('[data-category=security]').click();
  await page.screenshot({ path: info.outputPath('dark-german.png') });
  await page.setViewportSize({ width: 320, height: 600 });
  const open = page.locator('.settings-dialog');
  await expect(open.locator('.settings-card')).toBeInViewport();
  expect(await open.evaluate(e => e.scrollWidth - e.clientWidth)).toBeLessThanOrEqual(1);
  for (const button of await open.locator('.settings-segments button').all()) {
    await button.scrollIntoViewIfNeeded();
    await fits(button);
  }
  await page.screenshot({ path: info.outputPath('narrow-german.png') });
});
