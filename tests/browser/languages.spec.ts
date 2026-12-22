import { test, expect, type Page, type Locator } from '@playwright/test';
import { languages, translator, type Language } from '../../src/i18n/index.ts';

const codes = Object.keys(languages) as Language[];
const queueNames = ['任务队列', '任務佇列', 'Queue', 'キュー', '작업 대기열', 'File', 'Warteschlange'];
const accessNames = ['访问权限', '存取權限', 'Access permissions', 'アクセス権限', '접근 권한', 'Autorisations', 'Zugriffsrechte'];
const gear = '.gear-anchor > button';
const languageSelect = '[data-preference=language]';

/** Open the persistent menu without relying on any one language's accessible name. */
async function menu(page: Page) {
  if (!await page.locator(gear).isVisible()) await page.locator('.topbar > .icon-button').click();
  await page.locator(gear).click();
}

/** Check both launchers, their actual checked values and keyboard focus on return. */
async function checkSelection(page: Page, code: Language) {
  const t = translator(code);
  await expect(page.locator('html')).toHaveAttribute('lang', code);
  await expect(page.locator(gear)).toHaveAccessibleName(t('设置'));
  await menu(page);
  await expect(page.locator('[data-menu=language] .quick-value')).toHaveText(languages[code]);
  await page.locator('[data-menu=language]').hover();
  await expect(page.locator('[role=menuitemradio][aria-checked=true]')).toHaveText(languages[code]);
  await page.locator('[data-menu=settings]').click();
  await expect(page.locator(languageSelect)).toHaveValue(code);
  await expect(page.locator(languageSelect)).toHaveAccessibleName(t('语言'));
  await expect(page.locator('.settings-dialog h2')).toHaveText(t('设置'));
  await page.keyboard.press('Escape');
  await expect(page.locator(gear)).toBeFocused();
}

/** Fail on page overflow as well as clipping inside individual dialog or toolbar scroll boxes. */
async function fits(locator: Locator) {
  await expect(locator).toBeVisible();
  expect(await locator.evaluate(node => node.scrollWidth - node.clientWidth), String(locator)).toBeLessThanOrEqual(1);
}

test('seven languages: first launch, keyboard selection and a fresh window for each choice', async ({ context }) => {
  test.setTimeout(90000);
  let page = await context.newPage();
  await page.goto('/');
  await checkSelection(page, 'zh-cn');
  for (const code of [...codes.slice(1), codes[0]!]) {
    await menu(page);
    await page.locator('[data-menu=language]').press('ArrowRight');
    await page.keyboard.press('Home');
    for (let i = 0; i < codes.indexOf(code); i++) await page.keyboard.press('ArrowDown');
    await page.keyboard.press('Enter');
    await checkSelection(page, code);
    await page.close();
    page = await context.newPage();
    await page.goto('/');
    await checkSelection(page, code);
    await expect(page.locator('.welcome button')).toHaveText(translator(code)('打开项目'));
    await page.locator('.welcome button').click();
    await page.locator('dialog .dialog-row').first().click();
    const chat = page.frameLocator('iframe');
    await expect(chat.locator('html')).toHaveAttribute('lang', code);
    await expect(chat.locator('[data-role=remote-office-open]')).toHaveText(translator(code)('远程办公'));
    await chat.locator('[data-role=permission-mode-select]').click();
    await expect(chat.locator('.lls-access-menu')).toHaveAccessibleName(accessNames[codes.indexOf(code)]!);
    await page.keyboard.press('Escape');
    await page.locator('[data-area=parallel]').click();
    await expect(chat.locator('[data-role=messages]')).toContainText(translator(code)('并行任务区'));
    await expect(chat.locator('html')).toHaveAttribute('lang', code);
  }
});

test('seven languages: active queue, inline edit, selection and attachments survive every live switch', async ({ page }) => {
  await page.setViewportSize({ width: 1310, height: 900 });
  await page.clock.install();
  await page.goto('/');
  await page.locator('.welcome button').click();
  await page.locator('dialog .dialog-row').first().click();
  const chat = page.frameLocator('iframe');
  await expect(chat.locator('html')).toHaveAttribute('lang', 'zh-cn');
  const draft = chat.locator('[data-role=composer]');
  const active = chat.locator('[data-state=running]');
  const edit = chat.locator('[data-edit-id]');
  const pendingText = 'Untouched · 等待回答 · {area}';
  await draft.fill('主工作区 · Kein Ersatz'); await draft.press('Enter');
  await expect(active).toHaveCount(1);
  const item = await active.getAttribute('data-item-id');
  await draft.fill(pendingText); await draft.press('Enter');
  await chat.locator('[data-queue-action=begin]').click();
  await edit.fill('Unsaved edit · 未保存');
  const file = '添付-通知.txt';
  const picker = page.waitForEvent('filechooser');
  await chat.locator('[data-role=attach-file]').click();
  await (await picker).setFiles({ name: file, mimeType: 'text/plain', buffer: Buffer.from('local') });
  const text = 'Draft · 保留反向选区';
  await draft.fill(text);
  await draft.evaluate((el: HTMLTextAreaElement) => { el.dataset.original = 'yes'; el.setSelectionRange(1, 5, 'backward'); });
  await menu(page); await page.locator('[data-menu=settings]').click();
  for (const code of [...codes.slice(1), codes[0]!]) {
    await page.locator(languageSelect).selectOption(code);
    await expect(chat.locator('html')).toHaveAttribute('lang', code);
    await expect(chat.locator('.task-queue__title')).toHaveText(queueNames[codes.indexOf(code)]!);
    await expect(page.locator('.destination .area-symbol')).toHaveAccessibleName(translator(code)('主工作区'));
    await expect(page.locator('.edit-conversation-title')).toHaveAccessibleName(translator(code)('编辑标题'));
    await expect(page.locator('.destination strong')).toHaveText('主工作区 · Kein Ersatz');
    await expect(chat.locator('[data-role=user]')).toHaveText('主工作区 · Kein Ersatz');
    await expect(chat.locator('[data-role=attachments]')).toContainText(file);
    await expect(active).toHaveAttribute('data-item-id', item!);
    await expect(edit).toHaveValue('Unsaved edit · 未保存');
    await expect(draft).toHaveAttribute('data-original', 'yes');
    await expect(draft).toHaveValue(text);
    expect(await draft.evaluate((el: HTMLTextAreaElement) => [el.selectionStart, el.selectionEnd, el.selectionDirection])).toEqual([1,5,'backward']);
  }
  await page.keyboard.press('Escape');
  await chat.locator('[data-queue-action=cancel]').click();
  await expect(chat.locator('[data-state=waiting]')).toContainText(pendingText);
  await chat.locator('[data-queue-action=pause]').click();
  await chat.locator('[data-queue-action=stop]').click();
  await expect(chat.locator('[data-state=waiting]')).toHaveCount(1);
  await expect(chat.locator('[data-role=user]')).toHaveCount(1);
});

for (const code of ['fr', 'de'] as const) for (const width of [320, 760]) {
  test(`seven languages: ${code} ${width}px large fonts, long email and model, both palettes`, async ({ page }, info) => {
    await page.setViewportSize({ width: 1310, height: 960 });
    await page.goto('/');
    await page.locator('.welcome button').click(); await page.locator('dialog .dialog-row').first().click();
    const chat = page.frameLocator('iframe');
    await expect(chat.locator('html')).toHaveAttribute('lang', 'zh-cn');
    await menu(page); await page.locator('[data-menu=settings]').click();
    await page.locator(languageSelect).selectOption(code);
    await page.locator('.settings-segments').last().locator('button').last().click();
    await fits(page.locator('.settings-content'));
    await page.locator('[data-category=providers]').click();
    await page.locator('[data-launch=first]').click();
    const email = 'local.' + 'longaddress'.repeat(5) + '@example.invalid';
    const model = 'model-' + 'version-'.repeat(12) + 'final';
    await page.locator('[name=name]').fill(email);
    await page.locator('[name=modelId]').fill(model);
    await page.locator('[name=modelId]').press('Enter');
    await page.locator('.provider-form button[type=submit]').click();
    await page.setViewportSize({ width: width === 320 ? 320 : 1310, height: 960 });
    await expect(page.locator('[data-category=providers]')).toBeInViewport({ ratio: 1 });
    await expect(page.locator('.provider-row')).toHaveAttribute('title', email);
    await fits(page.locator('.provider-row')); await fits(page.locator('.settings-content'));
    await page.locator('.provider-row').hover();
    await page.screenshot({ path: info.outputPath(`${code}-${width}-provider.png`) });
    await page.locator('.settings-close').click();
    const chip = chat.locator('[data-role=composer-normal-chip]');
    await chip.click();
    await chat.locator('[data-role=model-picker-normal-select]').selectOption({ index: 0 });
    await chat.locator('[data-role=model-picker-save]').click();
    await chip.hover();
    expect(await chip.getAttribute('title')).toContain(model);
    await chat.locator('[data-role=permission-mode-select]').click();
    await fits(chat.locator('.lls-access-menu'));
    await page.keyboard.press('Escape');
    await chat.locator('[data-role=composer]').fill(email);
    await chat.locator('[data-role=send]').click();
    await chat.locator('[data-role=composer]').fill('Änderung · Vérification');
    await chat.locator('[data-role=composer]').press('Enter');
    await chat.locator('[data-role=composer]').fill('草稿 · Draft');
    for (const colorScheme of ['light','dark'] as const) {
      await page.emulateMedia({ colorScheme });
      await expect(chat.locator('html')).toHaveAttribute('data-theme', colorScheme);
      expect((await page.locator('iframe').boundingBox())?.width).toBe(width);
      for (const selector of ['body','.chat-input','.composer-toolbar__left','.composer-shortcut-bar','.task-queue__bar','.task-queue ol']) await fits(chat.locator(selector));
      await fits(page.locator('body')); await fits(page.locator('.topbar'));
      await expect(chat.locator('[data-queue-action=stop]')).toBeInViewport({ ratio: 1 });
      await expect(chat.locator('[data-role=send]')).toBeInViewport({ ratio: 1 });
      await expect(chat.locator('[data-role=user]')).toHaveText(email);
      await expect(chip).toContainText(model);
      await page.screenshot({ path: info.outputPath(`${code}-${width}-${colorScheme}.png`) });
    }
  });
}

/** Start a new browser process for each preference, never reusing a running window or a personal profile. */
test('seven languages: persisted choices survive browser process restarts', async ({ browser, baseURL }, info) => {
  test.setTimeout(120000);
  const profile = info.outputPath('language-profile');
  const sequence = [...codes.slice(1), codes[0]!];
  for (let index = 0; index <= sequence.length; index++) {
    const session = await browser.browserType().launchPersistentContext(profile, {
      baseURL, locale: index === 0 ? 'es-ES' : 'ja-JP', viewport: { width: 1180, height: 820 },
    });
    try {
      const window = session.pages()[0] ?? await session.newPage();
      await window.goto('/');
      await checkSelection(window, index === 0 ? 'en' : sequence[index - 1]!);
      const next = sequence[index];
      if (!next) break;
      await menu(window);
      await window.locator('[data-menu=settings]').click();
      await window.locator(languageSelect).selectOption(next);
      await expect(window.locator('html')).toHaveAttribute('lang', next);
      await window.keyboard.press('Escape');
      await checkSelection(window, next);
    } finally {
      await session.close();
    }
  }
});

test('seven languages: blocked storage reports once and still switches in place', async ({ page }) => {
  await page.addInitScript(() => Object.defineProperty(window, 'localStorage', { get() { throw new Error('Storage unavailable'); } }));
  await page.goto('/');
  await menu(page); await page.locator('[data-menu=language]').click();
  await page.getByRole('menuitemradio', { name: 'Deutsch' }).click();
  await expect(page.locator('html')).toHaveAttribute('lang', 'de');
  await expect(page.getByRole('alert')).toHaveCount(1);
  await expect(page.getByRole('alert')).toContainText('Speicher');
});
