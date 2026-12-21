import { expect, test, type Page } from '@playwright/test';
import type { AreaPolicy, ModelChoices } from '../../src/bridge/storage';
import type { Provider } from '../../src/settings/preferences';
import type { Target } from '../../src/shell/projects';

const first = 'fb852aaf-df9b-4621-b40f-da53fd7ee439';
const second = 'd6d1dfca-c480-4e4f-ad77-fc33f93bf747';
const regular = '56e3cd55-8b8d-4c7d-8882-08255d6778a2';
const backup = 'ca58e699-e775-4941-ae29-b2257bbcd8b2';
const longName = 'local/' + 'long-model-identifier-'.repeat(7);
const defaults: AreaPolicy = { reasoningEffort: 'auto', permissionMode: 'acceptEdits', autoCompact: false };
type AreaData = { policy: AreaPolicy; selection: ModelChoices };
type Args = Target & { change: { field: keyof AreaPolicy; value: unknown }; revision: string; choices: ModelChoices; provider: Provider };

/** Only the desktop IPC is replaced. The host survives renderer reloads but never touches user preferences. */
async function desktop(page: Page) {
  const revision = crypto.randomUUID();
  let rows: Provider[] = [
    { id: regular, revision, enabled: true, name: '本机服务', protocol: 'anthropic', models: ['shared', 'daily', longName], defaultModel: 'shared' },
    { id: backup, revision, enabled: true, name: '并行服务', protocol: 'openai-compatible', models: ['shared', 'flow'] },
  ];
  const records = new Map<string, AreaData>();
  const writes: string[] = [], errors: string[] = [];
  let fail = false;
  let delay: Promise<void> | undefined;
  let release!: () => void;
  /** Existing areas retain a snapshot, while the unconfigured second project uses the live fallback. */
  function area(id: string, name: string) {
    const key = `${id}:${name}`;
    const normal = id === first ? { providerId: regular, modelId: 'shared' } : null;
    if (!records.has(key)) records.set(key, { policy: { ...defaults }, selection: { normal, taskFlow: null, compaction: null } });
    return records.get(key)!;
  }
  page.on('pageerror', error => errors.push(error.message));
  await page.exposeFunction('areaIPC', async (cmd: string, args: Args) => {
    switch (cmd) {
      case 'list_projects': return { setup: { finished: true }, projects: [first, second].map((projectId, i) => ({ projectId,
        displayName: '网站', state: 'open', path: `/workspace/${i}/site` })) };
      case 'load_preferences': return null;
      case 'list_providers': return rows;
      case 'load_area': return { ...args, ...area(args.projectId, args.chatArea), state: 'open', messages: [],
        draft: { text: `草稿 ${args.chatArea}`, attachments: [] }, queue: { queueId: args.chatArea, items: [], paused: null, version: 0 } };
      case 'select_models': {
        if (args.revision !== rows[0]?.revision) throw '供应商配置已变化，请重新加载后重试。';
        writes.push(`${args.projectId}:${args.chatArea}:models`);
        area(args.projectId, args.chatArea).selection = args.choices;
        const model = args.choices.normal!;
        rows = rows.map(row => ({ ...row, defaultModel: row.id === model.providerId ? model.modelId : null }));
        return args.choices;
      }
      case 'select_area_policy': {
        const { field, value } = args.change;
        writes.push(`${args.projectId}:${args.chatArea}:${field}`);
        if (delay) await delay;
        if (fail) throw new Error('private native error');
        const record = area(args.projectId, args.chatArea);
        record.policy = { ...record.policy, [field]: value };
        return record.policy;
      }
      case 'edit_provider': {
        const revision = crypto.randomUUID();
        rows = rows.map(p => ({ ...p, revision, enabled: p.id === args.provider.id ? args.provider.enabled : p.enabled }));
        return rows;
      }
      default: errors.push(cmd); throw new Error(cmd);
    }
  });
  await page.addInitScript(() => {
    if (window === top) Object.assign(window, { isTauri: true, __TAURI_INTERNALS__: { invoke: Reflect.get(window, 'areaIPC') } });
  });
  await page.setViewportSize({ width: 1120, height: 740 });
  await page.emulateMedia({ colorScheme: 'dark' });
  await page.goto('/');
  const chat = page.frameLocator('iframe');
  const control = (role: string) => chat.locator(`[data-role=${role}]`);
  const normal = control('composer-normal-chip'), flow = control('composer-taskflow-chip');
  const effort = control('reasoning-effort-select'), access = control('permission-mode-select'), compact = control('auto-compact-toggle');
  const note = control('area-policy-note'), toast = control('chat-toast');
  const ordinary = control('model-picker-normal-select'), task = control('model-picker-taskflow-select'), compression = control('model-picker-compaction-select');
  const save = control('model-picker-save');
  /** Wait for the correct document, not just a mounted iframe left by the last destination. */
  async function open(project: number, name: 'main' | 'parallel') {
    await page.locator(`[data-project="/workspace/${project}/site"] [data-area=${name}]`).click();
    await expect(page.locator('.chat-mount')).toHaveAttribute('data-target', `${project ? second : first}:${name}`);
    await expect(control('composer')).toHaveValue(`草稿 ${name}`);
    await expect(note).toBeVisible();
  }
  await open(0, 'main');
  return { open, area, errors, writes, chat, normal, flow, effort, access, compact, note, toast, ordinary, task, compression, save,
    fail: () => { fail = true; }, hold: () => { delay = new Promise<void>(resolve => { release = resolve; }); }, release: () => release() };
}

test('model scope: separate toolbar choices, defaults and restored project areas', async ({ page }, info) => {
  const { open, area, errors, writes, chat, normal, flow, effort, access, compact, note, toast, ordinary, task, save } = await desktop(page);
  await expect(normal).toContainText('shared'); await expect(effort).toHaveValue('auto');
  await expect(access).toHaveText('受限访问'); await expect(compact).not.toBeChecked();
  await expect(note).toHaveText('下次请求生效');
  await normal.hover(); await normal.click();
  await expect(chat.locator('.model-picker__save-hint')).toContainText('当前请求不变');
  await ordinary.selectOption(`${regular}/daily`); await task.selectOption(`${backup}/flow`); await save.hover();
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('picker.png') });
  await save.click(); await expect(normal).toContainText('daily'); await expect(flow).toContainText('flow');
  await expect(toast).toHaveText('已保存，下次请求生效。当前请求不变。');
  await effort.selectOption('high'); await expect(effort).toBeEnabled(); await expect(effort).toHaveValue('high');
  await compact.click(); await expect(compact).toBeEnabled(); await expect(compact).toBeChecked();
  await access.click(); await chat.locator('.lls-access-option').last().hover();
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('access.png') });
  await chat.locator('.lls-access-option').last().click(); await expect(access).toHaveText('完全访问');
  await open(0, 'parallel');
  await expect(normal).toContainText('shared'); await expect(flow).toContainText('—');
  await expect(effort).toHaveValue('auto'); await expect(access).toHaveText('受限访问'); await expect(compact).not.toBeChecked();
  await flow.click(); await ordinary.selectOption(`${backup}/shared`); await task.selectOption(`${regular}/daily`); await save.click();
  await expect(normal).toHaveAttribute('title', new RegExp(backup));
  await effort.selectOption('low'); await expect(effort).toBeEnabled();
  await open(1, 'main'); await expect(normal).toHaveAttribute('title', new RegExp(backup));
  await page.locator('.gear-anchor > button').click(); await page.locator('[data-menu=settings]').click();
  await page.locator('[data-category=providers]').click(); await page.locator(`[data-launch="${backup}"]`).click();
  await expect(page.locator('.provider-details')).toBeVisible();
  await expect(page.locator('.provider-details')).not.toContainText('默认模型');
  await page.locator('.settings-close').click();
  await expect(effort).toHaveValue('auto'); await expect(compact).not.toBeChecked();
  await page.reload(); await open(0, 'main');
  await expect(normal).toContainText('daily'); await expect(flow).toContainText('flow');
  await expect(access).toHaveText('完全访问'); await expect(effort).toHaveValue('high'); await expect(compact).toBeChecked();
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('main.png') });
  await open(0, 'parallel'); await expect(normal).toHaveAttribute('title', new RegExp(backup));
  await expect(flow).toContainText('daily'); await expect(effort).toHaveValue('low'); await expect(access).toHaveText('受限访问');
  await expect(compact).not.toBeChecked();
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('parallel.png') });
  expect(writes).toEqual(['main:models', 'main:reasoningEffort', 'main:autoCompact', 'main:permissionMode', 'parallel:models', 'parallel:reasoningEffort'].map(item => `${first}:${item}`));
  expect(area(second, 'main').selection.normal).toBeNull(); expect(errors).toEqual([]);
});

test('model scope: a retired provider requires explicit re-selection, even with identical model names', async ({ page }, info) => {
  const { normal, ordinary, task, compression, note, save, area, writes, errors } = await desktop(page);
  await normal.click();
  await ordinary.selectOption(`${backup}/shared`); await task.selectOption(`${backup}/flow`); await compression.selectOption(`${backup}/shared`);
  await save.click(); await expect(normal).toHaveAttribute('title', new RegExp(backup));
  await page.locator('.gear-anchor > button').click(); await page.locator('[data-menu=settings]').click();
  await page.locator('[data-category=providers]').click(); await page.locator(`[data-launch="${backup}"]`).click();
  const enabled = page.getByRole('switch', { name: '启用供应商', exact: true });
  await enabled.click();
  await expect(enabled).not.toBeChecked(); await expect(enabled).toBeEnabled();
  await page.locator('.settings-close').click();
  await expect(note).toHaveText('模型不可用，请重新选择。'); await expect(normal).not.toContainText('shared');
  await normal.click();
  for (const select of [ordinary, task, compression]) await expect(select.locator('option:checked')).toBeDisabled();
  await expect(save).toBeDisabled();
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('disabled.png') });
  await ordinary.selectOption(`${regular}/shared`); await expect(save).toBeDisabled();
  await task.selectOption(''); await expect(save).toBeDisabled(); await compression.selectOption(''); await expect(save).toBeEnabled();
  expect(writes).toHaveLength(1); expect(area(first, 'main').selection.normal?.providerId).toBe(backup);
  await save.click(); await expect(note).toHaveText('下次请求生效');
  expect(area(first, 'main').selection).toEqual({ normal: { providerId: regular, modelId: 'shared' }, taskFlow: null, compaction: null });
  expect(errors).toEqual([]);
});

test('model scope: delayed receipts and rejected controls do not affect another document', async ({ page }) => {
  const { open, hold, release, fail, area, effort, toast, access, compact, errors } = await desktop(page);
  hold(); await effort.selectOption('xhigh'); await expect(effort).toBeDisabled();
  await open(0, 'parallel'); release(); await expect.poll(() => area(first, 'main').policy.reasoningEffort).toBe('xhigh');
  await expect(effort).toHaveValue('auto');
  // The shared toast stays mounted during fade-out. Check the accessibility state and payload, not its box.
  await expect(toast).toHaveAttribute('aria-hidden', 'true'); await expect(toast).toHaveText('');
  fail(); await compact.click(); await expect(compact).toBeEnabled(); await expect(compact).not.toBeChecked();
  await expect(toast).toHaveText('区域设置保存失败，请重新加载后重试。');
  await access.click(); await page.frameLocator('iframe').locator('.lls-access-option').last().click();
  await expect(access).toBeEnabled(); await expect(access).toHaveText('受限访问');
  await effort.selectOption('high'); await expect(effort).toBeEnabled(); await expect(effort).toHaveValue('auto');
  expect(area(first, 'parallel').policy).toEqual(defaults);
  await open(0, 'main'); await expect(effort).toHaveValue('xhigh'); expect(errors).toEqual([]);
});

test('model scope: 320px long names, wrapped controls and readable timing', async ({ page }, info) => {
  const { chat, normal, flow, ordinary, task, save, compact, access, note, effort, errors } = await desktop(page);
  await page.emulateMedia({ colorScheme: 'light' }); await page.setViewportSize({ width: 320, height: 690 });
  await normal.click(); await ordinary.selectOption(`${regular}/${longName}`); await task.selectOption(`${regular}/${longName}`);
  await expect(save).toBeInViewport({ ratio: 1 }); await save.click();
  await expect(normal).toHaveAttribute('title', new RegExp(longName)); await expect(flow).toContainText(longName);
  await normal.hover(); await expect(note).toBeInViewport({ ratio: 1 });
  for (const element of [chat.locator('body'), chat.locator('.composer-toolbar__left'), chat.locator('.composer-shortcut-bar')]) {
    expect(await element.evaluate(el => el.scrollWidth - el.clientWidth)).toBeLessThanOrEqual(1);
  }
  for (const element of [compact, access, effort, normal, flow]) await expect(element).toBeInViewport({ ratio: 1 });
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('narrow.png') });
  await access.click();
  const full = chat.locator('.lls-access-option').last();
  await full.hover();
  await expect(full).toContainText('生成和编辑图片可能收费，编辑时会上传原图');
  await expect(full).toBeInViewport({ ratio: 1 });
  expect(await full.evaluate(el => el.scrollWidth - el.clientWidth)).toBeLessThanOrEqual(1);
  await page.screenshot({ path: info.outputPath('access-narrow.png') });
  await full.click(); await expect(access).toHaveText('完全访问');
  await access.click(); await chat.locator('.lls-access-option').first().click();
  await expect(access).toHaveText('受限访问');
  expect(errors).toEqual([]);
});
