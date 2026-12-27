import { expect, test, type Page } from '@playwright/test';
import type { ModelChoices } from '../../src/bridge/storage';
import type { Provider } from '../../src/settings/preferences';
import { details, newModel, previewProvider, type CatalogAction } from '../../src/settings/modelSettings';

const projectId = '9ddd09c5-6aad-4c25-9659-44c684fe7464';
const url = 'https://fixture.invalid/v1';
const fixture: Provider = { id: 'ae264200-71c9-411d-a186-4ac76741b0e9', name: '本地样例', baseUrl: url,
  protocol: 'anthropic', enabled: true, models: ['local/one', 'local/two'], revision: crypto.randomUUID() };
type Request = { contextLength?: number; syncExisting?: boolean; retry?: boolean; provider?: Provider; apiKey?: string; requestId?: string; revision?: string; providerId?: string;
  model?: string; action?: CatalogAction; projectId?: string; chatArea?: string; choices?: ModelChoices;
  source?: { protocol: string; baseUrl: string; saved?: {providerId: string; revision: string} } };

/** Drive the real shell and chat iframe. Simulate only Tauri receipts; keep no submitted key in the recorder. */
async function desktop(page: Page, initial: Provider[] = [], discover?: (args: Request) => Promise<string[]>, vault?: 'locked' | 'ready' | 'recoveryRequired') {
  let retries = 0;
  let editGate: Promise<void> | undefined;
  let rows = initial;
  let defaultContextLength = 512000, defaultCompactionContextLength = 1000000, contextRevision = rows[0]?.revision ?? crypto.randomUUID();
  const contextWrites: Request[] = [];
  const snapshot = () => ({providers:rows,defaultContextLength,defaultCompactionContextLength,revision:contextRevision});
  const inGroup = (model:string, args:Request) => (model === 'compact-only') === (Reflect.get(args,'group') === 'compaction');
  const calls: string[] = [], errors: string[] = [], selections: Request[] = [];
  let pending: { id: string; reject: (reason: string) => void } | undefined;
  let outcome: 'pending' | 'success' | 'failure' | 'invalid' = 'pending';
  const keys: boolean[] = [], tested: string[] = [];
  /** All rows returned from a write must share a new revision. */
  function publish(next: Provider[]) {
    const revision = crypto.randomUUID();
    contextRevision = revision;
    rows = next.map(p => ({ ...p, revision }));
    return rows;
  }
  page.on('pageerror', error => errors.push(error.message));
  page.on('request', request => { if (request.url().includes('fixture.invalid')) errors.push('Renderer contacted provider'); });
  await page.exposeFunction('providerIPC', async (cmd: string, args: Request & { path?: string }) => {
    if (cmd === 'list_files' && args.projectId === projectId && args.path === '') return [];
    calls.push(cmd);
    switch (cmd) {
      case 'credential_vault': if (args.retry) { retries++; if (vault === 'locked') vault = 'ready'; } return vault;
      case 'list_projects': return { vault, setup: { finished: true }, projects: [{ projectId, path: '/workspace/sample', displayName: '隔离项目', state: 'open' }] };
      case 'load_preferences': case 'save_preferences': case 'check_environment_updates': return null;
      case 'list_providers': return snapshot();
      case 'preview_context': return {token:contextRevision, retired:0, rows:rows.flatMap(p => details(p).filter(m => inGroup(m.modelId,args)).map(m => ({
        provider:p.name, model:m.modelId, length:m.settings.contextLength, maxTokens:m.settings.maxTokens, disabled:!p.enabled || !m.enabled,
        uses:m.modelId==='compact-only'?[{project:'Sample',area:'parallel',compaction:true}]:[],
      })))};
      case 'set_default_context': {
        contextWrites.push(args);
        if (editGate) await editGate;
        if (args.revision !== contextRevision) throw '供应商配置已变化，请重新加载后重试。';
        if (!args.contextLength || typeof args.syncExisting !== 'boolean') throw new Error('Bad context request');
        const length=args.contextLength;
        if (Reflect.get(args,'group') === 'compaction') defaultCompactionContextLength=length;
        else defaultContextLength=length;
        if (args.syncExisting && Reflect.get(args,'preview') !== contextRevision) throw Error('stale preview');
        publish(rows.map(row => previewProvider(row, details(row).map(m => !args.syncExisting || !inGroup(m.modelId,args) ? m : {
          ...m, settings:{...m.settings,contextLength:length,maxTokens:Math.min(length,m.settings.maxTokens)},
        }))));
        return snapshot();
      }
      case 'load_area': return { ...args, state: 'open', selection: { normal: null, taskFlow: null, compaction: null }, messages: [],
        draft: { text: '原有草稿', attachments: [{ resourceId: '8d70512d-aca7-4540-945b-759c5292c846', name: '设计说明.md' }] },
        queue: { queueId: 'main', version: 1, items: [], paused: null } };
      case 'add_provider': case 'edit_provider': {
        if (cmd === 'edit_provider' && editGate) await editGate;
        const p = args.provider!;
        const previous = rows.find(row => row.id === p.id);
        if (!!previous !== (cmd === 'edit_provider') || previous?.revision !== p.revision || 'apiKey' in p || 'hasKey' in p) throw new Error('Bad edit');
        if (previous?.hasKey && previous.baseUrl !== p.baseUrl && !args.apiKey) throw '密钥未保存。更换地址或协议需重新输入密钥，请检查系统安全存储。';
        keys.push(!!args.apiKey);
        const next = { ...p, enabled: p.enabled !== false, hasKey: !!(args.apiKey || previous?.hasKey), defaultModel: p.enabled === false ? null : previous?.defaultModel };
        return publish(previous ? rows.map(r => r.id === p.id ? next : r) : [...rows, next]);
      }
      case 'change_catalog': {
        if (editGate) await editGate;
        const row = rows.find(p => p.id === args.providerId);
        const a = args.action!;
        if (!row || !a || args.revision !== row.revision || args.apiKey) throw new Error('Unexpected catalog request');
        if (a.kind === 'deleteProvider') return publish(rows.filter(p => p !== row));
        const items = new Map(details(row).map(m => [m.modelId, m]));
        if (a.kind === 'remove') items.delete(a.modelId);
        else if (a.kind === 'toggle') items.set(a.modelId, { ...items.get(a.modelId)!, enabled: a.enabled });
        else if (a.kind === 'add') {
          for (const id of a.modelIds) { expect(items.has(id)).toBe(false); items.set(id, newModel(id)); }
        } else items.set(a.modelId, { modelId: a.modelId, settings: a.settings, enabled: a.enabled });
        return publish(rows.map(p => p === row ? previewProvider(row, [...items.values()]) : p));
      }
      case 'select_models': selections.push(args); return args.choices;
      case 'fetch_provider_models':
        if (!discover || !args.requestId || !args.source || args.provider || args.model) {
          errors.push('Unexpected model list request'); throw new Error('Wrong list request');
        }
        return discover(args);
      case 'test_provider':
        if (args.revision !== rows[0]?.revision || !args.requestId || !rows.some(p => p.id === args.providerId && p.models.includes(args.model!))) throw new Error('Wrong test');
        tested.push(args.model!);
        if (outcome === 'success') return { input: 13, output: 7 };
        if (outcome === 'failure') throw '认证失败，请检查密钥和模型权限。';
        if (outcome === 'invalid') return {};
        return new Promise((_, reject) => { pending = { id: args.requestId!, reject }; });
      case 'cancel_provider_test':
        if (discover && args.requestId && !pending) return true;
        if (!pending || pending.id !== args.requestId) throw new Error('Wrong cancellation');
        pending.reject('已取消测试。'); pending = undefined; return true;
      default: errors.push(cmd); throw new Error('Unexpected IPC');
    }
  });
  await page.addInitScript(() => {
    if (window === top) Object.assign(window, { isTauri: true, __TAURI_INTERNALS__: { invoke: Reflect.get(window, 'providerIPC') } });
  });
  await page.setViewportSize({ width: 1150, height: 800 });
  await page.emulateMedia({ colorScheme: 'dark' });
  await page.goto('/');
  await page.locator('[data-area=main]').click();
  const chat = page.frameLocator('iframe');
  await expect(chat.locator('[data-role=composer]')).toHaveValue('原有草稿');
  await page.locator('.gear-anchor > button').click();
  await page.locator('[data-menu=settings]').click();
  await page.locator('[data-category=providers]').click();
  return { contextWrites, invalidate: () => publish(rows), retries: () => retries, rows: () => rows, calls, errors, keys, tested, selections, chat, outcome: (next: typeof outcome) => { outcome = next; },
    holdEdit() {
      let release!: () => void;
      editGate = new Promise<void>(resolve => { release = resolve; });
      return release;
    },
    button: (name: string) => page.locator('.providers').getByRole('button', { name, exact: true }) };
}

test('global context: future only, stale revision, per-model override and all providers', async ({page}, info) => {
  const old = newModel('local/one',1_000_000), disabled = newModel('custom',140000);
  disabled.enabled=false; disabled.settings.maxTokens=96000; disabled.settings.temperature=0.4;
  const {rows,button,contextWrites,errors,holdEdit,invalidate,chat} = await desktop(page,[
    previewProvider(fixture,[old]),previewProvider({...fixture,id:crypto.randomUUID(),enabled:false,name:'Other'},[disabled]),
  ]);
  const card=page.locator('.context-default'), edit=button('修改默认上下文'), dialog=card.locator('dialog');
  const field=dialog.locator('[name=defaultContextLength]'), save=dialog.locator('[type=submit]');
  await expect(card).toContainText('512000 tokens'); await edit.hover(); await page.screenshot({path:info.outputPath('context-list.png')});
  await edit.press('Enter'); await expect(field).toBeFocused(); await expect(dialog.locator('[value=new]')).toBeChecked();
  for(const bad of ['0','1.5','4294967296','']) {await field.fill(bad);await expect(save).toBeDisabled();await expect(dialog.getByRole('alert')).toBeVisible();}
  await page.keyboard.press('Escape'); await expect(dialog).toHaveCount(0); await expect(edit).toBeFocused();expect(contextWrites).toEqual([]);
  await edit.click(); await field.fill('64000'); invalidate(); await save.click(); await expect(dialog.getByRole('alert')).toContainText('已变化');
  await dialog.getByRole('button',{name:'重新加载'}).click(); await expect(field).toHaveValue('512000');
  await field.fill('64000'); await save.click();await expect(card).toContainText('已有模型保持不变');
  expect(rows().flatMap(details).map(m=>m.settings.contextLength)).toEqual([1000000,140000]);
  await page.locator('.provider-row').first().click();await button('添加模型').click();
  const model=page.locator('.model-editor'); await expect(model.locator('[name=contextLength]')).toHaveValue('64000');
  await model.locator('[name=modelId]').fill('extra'); await model.locator('[name=contextLength]').fill('98000');
  await model.locator('button[type=submit]').click();await expect(model).toHaveCount(0);await button('返回供应商列表').click();
  await edit.click();await expect(field).toHaveValue('64000');await dialog.locator('[value=all]').check();
  await expect(dialog).toContainText('3 个'); await expect(dialog).toContainText('1 个模型的最大输出');
  await expect(save).toBeEnabled();const release=holdEdit();await save.click();await expect(save).toBeDisabled();
  await page.keyboard.press('Escape');await expect(dialog).toBeVisible();release();await expect(dialog).toHaveCount(0);
  await expect(card).toContainText('已同步本组全部模型');expect(contextWrites.map(a=>a.syncExisting)).toEqual([false,false,true]);
  expect(rows().flatMap(details).map(m=>m.settings.contextLength)).toEqual([64000,64000,64000]);
  expect(rows()[1]).toMatchObject({enabled:false,modelDetails:[{enabled:false,settings:{temperature:0.4,maxTokens:64000}}]});
  await expect(chat.locator('[data-role=composer]')).toHaveValue('原有草稿'); expect(errors).toEqual([]);
});

test('global context: compaction sync shows area ownership and preserves ordinary overrides',async({page},info)=>{
  const compact = newModel('compact-only',700000), normal = newModel('same-provider',180000);
  compact.enabled = false;
  const {rows,contextWrites,errors} = await desktop(page,[previewProvider(fixture,[normal,compact])]);
  const card=page.locator('.context-default'), dialog=card.locator('dialog');
  await expect(card.locator('.preference-row').first()).toContainText('1000000 tokens');
  await card.locator('[data-group=compaction] button').press('Enter');
  await dialog.locator('input[type=number]').fill('2000000');
  await dialog.locator('[value=all]').check();
  await dialog.locator('summary').press('Enter');
  await expect(dialog).toContainText('Sample / 并行任务区'); await expect(dialog).toContainText('已停用 1 个');
  await expect(dialog).not.toContainText('same-provider');
  await dialog.screenshot({path:info.outputPath('context-preview.png')});
  await dialog.locator('[type=submit]').click(); await expect(dialog).toHaveCount(0);
  await expect(card).toContainText('2000000 tokens'); await expect(card).toContainText('512000 tokens');
  expect(rows().flatMap(details).map(m=>m.settings.contextLength)).toEqual([180000,2000000]);
  expect(contextWrites).toMatchObject([{group:'compaction',syncExisting:true,contextLength:2000000}]);
  expect(errors).toEqual([]);
});

test('global context: seven locales fit at 320 px, both themes, cancel without saving',async({page},info)=>{
  const {contextWrites,errors}=await desktop(page,[fixture]);
  const root=page.locator('.settings-dialog');
  for(const language of ['zh-cn','zh-tw','en','ja','ko','fr','de']) {
    await page.setViewportSize({width:1120,height:820});await root.locator('[data-category=general]').click();
    await root.locator('[data-preference=language]').selectOption(language);
    await root.locator('.settings-segments').last().locator('button').last().click();
    await root.locator('[data-category=providers]').click(); await page.setViewportSize({width:320,height:760});
    await page.emulateMedia({colorScheme:language==='de'?'light':'dark'});
    const card=root.locator('.context-default'), dialog=card.locator('dialog');
    await expect(card).toBeVisible();expect(await card.evaluate(el=>el.scrollWidth-el.clientWidth)).toBeLessThanOrEqual(1);
    await card.locator('[data-group=normal] button').click();await dialog.locator('[value=all]').check();await dialog.locator('[type=submit]').hover();
    expect(await dialog.evaluate(el=>el.scrollWidth-el.clientWidth)).toBeLessThanOrEqual(1);
    if (language==='de'||language==='zh-cn') await page.screenshot({path:info.outputPath(`context-${language}.png`)});
    await dialog.locator('[type=button]').click(); await expect(dialog).toHaveCount(0);
  }
  expect(contextWrites).toEqual([]);expect(errors).toEqual([]);
});

test('model list: filter, merge manual IDs, deselect and save only the chosen models', async ({ page }, info) => {
  const long = 'vision/' + 'long-model-'.repeat(12);
  const sources: Request['source'][] = [];
  const { button, rows, calls, errors } = await desktop(page, [], async request => {
    sources.push(request.source);
    return ['chat-pro', 'chat-lite', 'chat-pro', 'image', long];
  });
  await button('添加供应商').click();
  const input = page.locator('[name=modelId]');
  await expect(page.locator('.provider-form textarea')).toHaveCount(0);
  await button('自动拉取').click();
  await expect(page.locator('.provider-models [role=alert]')).toContainText('请先填写服务地址');
  await page.locator('[name=name]').fill('示例服务');
  await page.locator('[name=baseUrl]').fill(url);
  await input.fill(' custom/image '); await input.press('Enter');
  expect(sources).toHaveLength(0);
  await button('自动拉取').hover(); await button('自动拉取').click();
  const list = page.locator('.provider-models');
  const chips = list.locator('.model-chip');
  await expect(list.getByRole('checkbox')).toHaveCount(4);
  expect(sources).toEqual([{ protocol: 'anthropic', baseUrl: url }]);
  await expect(chips).toHaveText(['custom/image']);
  const filter = list.getByRole('searchbox');
  await filter.fill('nothing'); await expect(list.getByRole('status')).toContainText('没有匹配');
  await filter.fill('CHAT'); await button('全选结果').click();
  await expect(chips).toHaveText(['custom/image','chat-pro','chat-lite']);
  await button('取消全选').click(); await expect(chips).toHaveText(['custom/image']);
  await filter.clear(); await list.getByRole('checkbox',{name:'chat-pro'}).click();
  await list.scrollIntoViewIfNeeded(); await list.getByRole('checkbox',{name:'chat-lite'}).hover();
  await page.screenshot({path:info.outputPath('picker.png')});
  await button('移除模型 chat-pro').click(); await expect(list.getByRole('checkbox',{name:'chat-pro'})).not.toBeChecked();
  await page.setViewportSize({width:320,height:760}); await page.emulateMedia({colorScheme:'light'});
  await filter.fill('vision'); await button('全选结果').click(); await list.scrollIntoViewIfNeeded();
  await expect(chips).toHaveText(['custom/image',long]);
  for (const selector of ['.settings-content','.provider-form','.provider-models','.model-options','.model-chips']) {
    expect(await page.locator(selector).evaluate(node=>node.scrollWidth-node.clientWidth)).toBeLessThanOrEqual(1);
  }
  await page.screenshot({path:info.outputPath('picker-narrow.png')});
  await input.fill('last-unsent'); expect(rows()).toHaveLength(0);
  await button('保存').click(); await expect(page.locator('.provider-row')).toBeVisible();
  expect(rows()[0]?.models).toEqual(['custom/image',long,'last-unsent']);
  expect(calls).not.toContain('test_provider'); expect(errors).toEqual([]);
});

test('model list: empty, failure, cancel and changed destination retain existing choices', async ({ page }, info) => {
  let attempt = 0;
  const sources: Request['source'][] = [];
  const late: ((ids:string[])=>void)[] = [];
  const { button, calls, rows, errors } = await desktop(page, [{...fixture,hasKey:true}], async request => {
    sources.push(request.source);
    if (request.apiKey) throw new Error('Unexpected editor key');
    if (++attempt === 1) return [];
    if (attempt === 2) throw 'private upstream message';
    return new Promise<string[]>(resolve => late.push(resolve));
  });
  await page.locator('.provider-row').click(); await button('编辑供应商').click();
  const group = page.locator('.provider-models');
  await button('自动拉取').click(); await expect(group.getByRole('status')).toContainText('未返回模型');
  expect(sources[0]).toEqual({protocol:fixture.protocol,baseUrl:url,saved:{providerId:fixture.id,revision:fixture.revision}});
  await button('自动拉取').click(); await expect(group.getByRole('alert')).toHaveText('无法拉取模型，请检查服务地址或手动添加。');
  await expect(group).not.toContainText('private upstream'); await expect(group.getByRole('status')).toHaveCount(0);
  await page.screenshot({path:info.outputPath('picker-failed.png')});
  await button('自动拉取').click(); await expect(button('保存')).toBeDisabled(); await button('取消拉取').click();
  await expect(group.getByRole('status')).toHaveText('已取消拉取。');
  await button('自动拉取').click(); await expect.poll(()=>late.length).toBe(2);
  await page.locator('[name=baseUrl]').fill('https://other.invalid/v1');
  await expect.poll(()=>calls.filter(c=>c==='cancel_provider_test').length).toBe(2);
  for (const respond of late) respond(['stale-result']);
  await expect(button('保存')).toBeEnabled();
  await expect(group.locator('.model-chip')).toHaveText(fixture.models);
  await expect(group.getByRole('checkbox')).toHaveCount(0);
  await button('取消').click(); expect(rows()[0]?.models).toEqual(fixture.models);
  expect(calls).not.toContain('edit_provider'); expect(attempt).toBe(4); expect(errors).toEqual([]);
});

test('save, edit and toggle without changing the workspace model; chat receives enabled pairs only', async ({ page }, info) => {
  const { rows, keys, calls, errors, selections, chat, button } = await desktop(page);
  await button('添加供应商').click();
  await page.locator('[name=name]').fill('本机转发');
  await page.locator('[name=protocol]').click();
  await page.getByRole('option', { name: 'openai-compatible' }).click();
  await page.locator('[name=baseUrl]').fill(url);
  for (const id of ['local/one', 'local/two']) {
    await page.locator('[name=modelId]').fill(id);
    await button('手动添加').click();
  }
  await button('保存').hover();
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('form.png') });
  const key = page.locator('[name=apiKey]');
  await expect(key).toHaveAttribute('type', 'password');
  await key.fill('test-input-only');
  await button('保存').click();
  const row = page.locator('.provider-row');
  await expect(row).toBeFocused();
  await row.hover(); await row.click();
  await expect(page.locator('.provider-details [role=status]')).toHaveText('未测试连接');
  await button('编辑供应商').click();
  await expect(key).toHaveValue('');
  await expect(key).toHaveAttribute('placeholder', '已保存，留空不变');
  await page.locator('[name=name]').fill('编辑后的服务');
  await page.locator('[name=baseUrl]').fill('https://changed.invalid');
  await button('保存').click();
  await expect(page.getByRole('alert')).toContainText('需重新输入密钥');
  await expect(page.locator('[name=name]')).toHaveValue('编辑后的服务');
  await page.locator('[name=baseUrl]').fill(url);
  await button('保存').click();
  await expect(page.locator('.provider-details')).toContainText('编辑后的服务');
  expect(keys).toEqual([true, false]);
  const detail = page.locator('.provider-details');
  await expect(detail.locator(':scope > .settings-card')).toHaveCount(2);
  await expect(detail).not.toContainText(/默认模型|2 个模型/);
  await expect(detail.locator('[name=chosenModel]')).toHaveCount(0);
  const probe = detail.locator('.connection-test').getByRole('combobox', {name:'测试模型'});
  await probe.click();
  await page.getByRole('option', { name: 'local/two' }).click();
  await expect(probe).toHaveText('local/two');
  expect(rows()[0]?.defaultModel).toBeUndefined();
  expect(selections).toHaveLength(0);
  expect(calls).not.toContain('select_default');
  await button('测试连接').hover();
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('details.png') });
  const chip = chat.locator('[data-role=composer-normal-chip]');
  await expect(chip).not.toContainText('local/two');
  const enabled = page.getByRole('switch', { name: '启用供应商', exact: true });
  await expect(enabled).toBeChecked(); await expect(enabled).toHaveAttribute('title','停用');
  await enabled.click();
  await expect(enabled).not.toBeChecked(); await expect(enabled).toHaveAttribute('title','启用');
  await expect(button('测试连接')).toBeDisabled();
  await expect(chip).not.toContainText('local/two');
  await expect(enabled).toBeFocused();
  await page.keyboard.press('Escape'); await expect(row).toContainText('已停用');
  await expect(row).toBeFocused();
  await row.click(); await enabled.click(); await expect(button('测试连接')).toBeEnabled();
  await expect(enabled).toBeChecked(); await expect(enabled).toBeFocused();
  await page.keyboard.press('Escape'); await expect(row).toBeFocused();
  await page.keyboard.press('Escape');
  await chip.click();
  const normal = chat.locator('[data-role=model-picker-normal-select]');
  await expect(normal.locator('option')).toHaveCount(2);
  await normal.selectOption({ index: 0 });
  await chat.locator('[data-role=model-picker-taskflow-select]').selectOption({ index: 2 });
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('picker.png') });
  await chat.locator('[data-role=model-picker-save]').click();
  await expect(chip).toContainText('local/one');
  const providerId = rows()[0]!.id;
  expect(selections).toEqual([{ projectId, chatArea: 'main', revision: rows()[0]!.revision,
    prior:{normal:null,taskFlow:null,compaction:null}, preview:undefined, choices: {
    normal: { providerId, modelId: 'local/one' }, taskFlow: { providerId, modelId: 'local/two' }, compaction: null } }]);
  await expect(chat.locator('[data-role=composer]')).toHaveValue('原有草稿');
  await expect(chat.locator('[data-role=attachments]')).toContainText('设计说明.md');
  await page.screenshot({ path: info.outputPath('chosen.png') });
  expect(calls).not.toContain('test_provider');
  expect(errors).toEqual([]);
});

test('R-L1 provider cancellation and busy switches return only to their own launcher', async ({page}, info) => {
  const {button, calls, errors, holdEdit} = await desktop(page, [fixture]);
  await page.locator('.provider-row').press('Enter');
  const provider = page.locator('.catalog-identity .settings-switch');
  const model = page.locator('[data-model-id="local/one"]').getByRole('switch');
  expect.soft(await provider.getAttribute('role')).toBe('switch');
  expect.soft(await provider.getAttribute('type')).toBe('button');
  const remove = page.locator('.catalog-head .catalog-danger');
  for (const byKey of [false, true]) {
    await button('编辑供应商').focus(); await remove.hover();
    if (byKey) await remove.press('Enter'); else await remove.click();
    await expect(button('取消')).toBeFocused();
    if (byKey) await page.keyboard.press('Escape'); else await button('取消').click();
    await expect(page.locator('.model-editor')).toHaveCount(0);
    expect.soft(await remove.evaluate(el => el === document.activeElement)).toBe(true);
  }
  expect(calls).not.toContain('change_catalog');
  for (const move of [false, true]) {
    const release = holdEdit();
    try {
      await model.hover(); await model.press('Space'); await expect(model).toBeDisabled();
      if (move) await button('隐藏模型').focus();
    } finally { release(); }
    await expect(model).toBeEnabled(); await expect(model).toBeChecked({checked:move});
    expect.soft(await (move ? button('隐藏模型') : model).evaluate(el => el === document.activeElement)).toBe(true);
  }
  await provider.hover();
  await info.attach('z34-rl1-switch.png', {contentType:'image/png', body:await page.locator('.catalog-card').screenshot({animations:'disabled'})});
  expect(calls.filter(c => c === 'change_catalog')).toHaveLength(2);
  expect(calls).not.toContain('test_provider'); expect(errors).toEqual([]);
});

test('a late provider toggle preserves the newer keyboard target inside settings', async ({ page }) => {
  const { button, calls, errors, holdEdit } = await desktop(page, [fixture]);
  const row = page.locator('.provider-row');
  await row.click();
  const release = holdEdit();
  const enabled = page.getByRole('switch', { name: '启用供应商', exact: true });
  try {
    await enabled.press('Space');
    await expect(enabled).toBeDisabled();
    await button('隐藏模型').press('Space');
    await expect(button('查看模型')).toBeFocused();
  } finally { release(); }
  await expect(enabled).toBeEnabled(); await expect(enabled).not.toBeChecked();
  await expect(button('查看模型')).toBeFocused();
  await page.keyboard.press('Escape');
  await expect(row).toBeFocused();
  await expect(row).toContainText('已停用');
  expect(calls.filter(c => c === 'edit_provider' || c === 'test_provider')).toEqual(['edit_provider']);
  expect(errors).toEqual([]);
});

test('optional test requires a matching receipt; cancellation, model change and failure clear success', async ({ page }) => {
  const { button, calls, outcome, errors, tested, rows, selections } = await desktop(page, [{...fixture, defaultModel:'local/one'}]);
  await page.locator('.provider-row').click();
  const status = page.locator('.provider-details [role=status]');
  const check = button('测试连接');
  await check.click(); await expect(status).toHaveText('正在测试…');
  await button('取消测试').click(); await expect(status).toHaveText('已取消测试。');
  outcome('success'); await check.click(); await expect(status).toHaveText('连接测试通过');
  await expect(page.locator('.provider-details')).toContainText('输入 13 · 输出 7 词元');
  await page.getByRole('combobox', { name: '测试模型' }).click();
  await page.getByRole('option', { name: 'local/two' }).click();
  await expect(status).toHaveText('未测试连接');
  await expect(page.locator('.provider-details')).not.toContainText('输出 7');
  outcome('failure'); await check.click(); await expect(page.getByRole('alert')).toContainText('认证失败');
  outcome('invalid'); await check.click(); await expect(page.getByRole('alert')).toContainText('连接测试失败');
  await expect(page.locator('.provider-details')).not.toContainText('连接测试通过');
  outcome('pending'); await check.click(); await expect(status).toHaveText('正在测试…');
  await page.keyboard.press('Escape');
  await expect.poll(() => calls.filter(c => c === 'cancel_provider_test').length).toBe(2);
  expect(tested).toEqual(['local/one', 'local/one', 'local/two', 'local/two', 'local/two']);
  expect(rows()[0]?.defaultModel).toBe('local/one'); expect(selections).toHaveLength(0);
  expect(calls).not.toContain('select_default');
  expect(errors).toEqual([]);
});

test('settings: add is the only provider action and cancel preserves existing rows', async ({ page }, info) => {
  const { rows, calls, errors, button } = await desktop(page, [fixture]);
  const header = page.locator('.providers .provider-heading');
  await expect(header.locator('button')).toHaveCount(1);
  await expect(page.locator('.providers')).not.toContainText(/VS Code|导入/);
  const add = button('添加供应商');
  await add.hover();
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('manual-settings.png') });
  await add.click();
  await expect(page.locator('.provider-form [name=name]')).toBeVisible();
  await button('取消').click();
  await expect(add).toBeFocused();
  await expect(page.locator('.provider-row')).toHaveCount(1);
  expect(rows()).toEqual([fixture]);
  expect(calls.filter(c => /import|test_provider|edit_provider|add_provider/.test(c))).toEqual([]);
  expect(errors).toEqual([]);
});

test('per-model settings: natural order, cache precedence, edit, disable, merge and delete', async ({ page }, info) => {
  const provider: Provider = { ...fixture, protocol: 'v1-response', hasKey: true, models: ['chat-10','chat-2','chat-1'], defaultModel: 'chat-2' };
  const { button, rows, calls, errors, chat } = await desktop(page, [provider], async args => {
    expect(args.source?.saved?.providerId).toBe(provider.id);
    return ['chat-2','chat-10','chat-4'];
  });
  await page.locator('.provider-row').click();
  const item = (id: string) => page.locator(`[data-model-id="${id}"]`);
  const edit = item('chat-2').getByText('编辑', {exact:true});
  const modal = page.locator('.model-editor');
  const field = (name:string) => modal.locator(`[name=${name}]`);
  const choose = async (name: string, value: string) => {
    await field(name).click(); await modal.locator(`[data-value="${value}"]`).click();
  };
  await button('隐藏模型').click(); await expect(item('chat-2')).toHaveCount(0); await button('查看模型').click();
  await expect(page.locator('.catalog-table tbody td:first-child')).toHaveText(['chat-1','chat-2','chat-10']);
  await item('chat-10').getByRole('switch').click(); await expect(item('chat-10').getByRole('switch')).not.toBeChecked();
  await edit.hover(); await page.screenshot({path:info.outputPath('models.png'), animations:'disabled'});
  await edit.click(); await expect(field('modelId')).toBeDisabled(); await expect(field('displayName')).toBeFocused();
  await expect(field('contextLength')).toHaveValue('512000'); await expect(field('maxTokens')).toHaveValue('0');
  await expect(field('samplingMode')).toHaveText('仅温度'); await expect(field('enabled')).toBeChecked();
  await expect(modal).not.toContainText(/显示在顶部|视觉|工具调用/);
  await page.screenshot({path:info.outputPath('editor.png'), animations:'disabled'});
  await field('displayName').fill('常用模型'); await field('contextLength').fill('240000');
  await field('maxTokens').fill('250000'); await button('保存').click(); await expect(modal.getByRole('alert')).toContainText('上下文长度');
  await field('maxTokens').fill('8192'); await field('temperature').fill('0'); await field('topP').fill('0.8');
  await choose('samplingMode','both'); await field('cacheMode').click();
  const pass = modal.locator('[data-value=passthrough]'); await pass.hover();
  await page.screenshot({path:info.outputPath('cache.png'),animations:'disabled'});
  await pass.click(); await field('explicitCache').check(); await expect(field('cacheMode')).toBeDisabled();
  await choose('reasoningMode','off'); await button('保存').click(); await expect(modal).toHaveCount(0);
  await expect(item('chat-2')).toContainText('常用模型');
  await expect(chat.locator('[data-role=composer-normal-chip]')).toContainText('常用模型');
  await button('拉取模型').click(); await expect(item('chat-4')).toBeVisible();
  expect(rows()[0]!.models).toEqual(['chat-2','chat-1','chat-4']);
  expect(rows()[0]!.modelDetails?.find(m => m.modelId==='chat-2')?.settings).toEqual({displayName:'常用模型',contextLength:240000,maxTokens:8192,temperature:0,topP:0.8,samplingMode:'both',cacheMode:'passthrough',explicitCache:true,reasoningMode:'off'});
  await edit.click(); await expect(field('explicitCache')).toBeChecked(); await field('explicitCache').uncheck();
  await expect(field('cacheMode')).toHaveAttribute('value','passthrough'); await page.keyboard.press('Escape');
  await expect(modal).toHaveCount(0); await button('添加模型').click(); await field('modelId').fill('chat-3');
  await button('保存').click(); await expect(item('chat-3')).toBeVisible();
  await item('chat-3').getByText('删除').click(); await button('取消').click(); await expect(item('chat-3')).toBeVisible();
  await item('chat-3').getByText('删除').click(); await button('确认删除').click(); await expect(item('chat-3')).toHaveCount(0);
  await page.locator('.catalog-head .catalog-danger').click(); await button('确认删除').click();
  await expect(page.locator('.provider-empty')).toBeVisible(); expect(rows()).toHaveLength(0);
  expect(calls).not.toContain('test_provider'); expect(errors).toEqual([]);
});

test('narrow detail and edit form wrap long labels and keep actions reachable', async ({ page }, info) => {
  const model = 'local/' + 'long-model-id'.repeat(9);
  const { button, errors } = await desktop(page, [{ ...fixture, name: '长名称'.repeat(14), models: [model], defaultModel: model, baseUrl: url + '/' + 'long-path'.repeat(9) }]);
  await page.emulateMedia({ colorScheme: 'light' });
  await page.setViewportSize({ width: 320, height: 740 });
  await page.locator('.provider-row').click();
  await expect(page.locator('.connection-test [role=combobox]')).toHaveCount(0);
  await expect(page.locator('.provider-details')).not.toContainText('默认模型');
  const table = page.locator('.catalog-table');
  await table.scrollIntoViewIfNeeded();
  await page.screenshot({path:info.outputPath('models-narrow.png'),animations:'disabled'});
  await table.getByText('编辑').click();
  const editor = page.locator('.model-editor');
  await expect(editor.locator('[name=explicitCache]')).toBeDisabled();
  await expect(editor.locator('[name=modelId]')).toHaveValue(model);
  await editor.locator('[name=cacheMode]').click();
  await expect(editor.getByRole('listbox')).toBeInViewport();
  await page.screenshot({path:info.outputPath('editor-narrow.png'),animations:'disabled'});
  expect(await editor.evaluate(el => el.scrollWidth - el.clientWidth)).toBeLessThanOrEqual(1);
  await page.keyboard.press('Escape'); await expect(editor).toBeVisible();
  await page.keyboard.press('Escape'); await expect(editor).toHaveCount(0);
  await button('测试连接').scrollIntoViewIfNeeded();
  await expect(button('测试连接')).toBeInViewport({ ratio: 1 });
  for (const selector of ['.settings-content', '.provider-details', '.preference-row', '.provider-details .connection-test']) {
    expect(await page.locator(selector).evaluateAll(nodes => Math.max(...nodes.map(n => n.scrollWidth - n.clientWidth)))).toBeLessThanOrEqual(1);
  }
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('narrow.png') });
  await button('编辑供应商').click();
  await expect(page.locator('.model-chip')).toHaveText([model]);
  await button('取消').click(); await expect(button('编辑供应商')).toBeFocused();
  expect(errors).toEqual([]);
});


test('vault: upgrade keeps metadata, prevents anonymous requests, retries only on click', async ({ page }, info) => {
  const { button, calls, errors, retries } = await desktop(page, [{ ...fixture, needsKey: true, hasKey: false }], undefined, 'locked');
  await page.setViewportSize({ width: 320, height: 720 });
  const notice = page.locator('.vault-notice');
  await expect(notice).toContainText('凭据库已锁定');
  await expect(page.locator('.provider-row')).toContainText('待填写密钥');
  await button('重试解锁').hover();
  expect(await notice.evaluate(el => el.scrollWidth - el.clientWidth)).toBeLessThanOrEqual(1);
  await page.screenshot({ path: info.outputPath('vault-locked.png') });
  expect(retries()).toBe(0);
  await button('重试解锁').click(); await expect(notice).toHaveCount(0); expect(retries()).toBe(1);
  await page.locator('.provider-row').click();
  await expect(button('拉取模型')).toBeDisabled(); await expect(button('测试连接')).toBeDisabled();
  await button('编辑供应商').click();
  const key = page.locator('[name=apiKey]');
  await expect(key).toHaveValue(''); await expect(key).toHaveAttribute('placeholder','请重新填写并保存密钥。');
  await button('自动拉取').click(); await expect(key).toBeFocused();
  await button('保存').click(); await expect(key).toBeFocused();
  await expect(page.locator('.provider-form [role=alert]')).toHaveCount(1);
  expect(calls.filter(c => ['fetch_provider_models','edit_provider','test_provider'].includes(c))).toEqual([]);
  await page.screenshot({ path: info.outputPath('vault-refill.png') });
  await key.fill('isolated-replacement'); await button('保存').click();
  await expect(page.locator('.provider-details')).toContainText('已保存密钥');
  await expect(button('测试连接')).toBeEnabled(); expect(retries()).toBe(1); expect(errors).toEqual([]);
});

test('vault: recovery does not overwrite files or offer a retry', async ({page},info) => {
  const { calls, retries, errors } = await desktop(page,[{...fixture,hasKey:true}],undefined,'recoveryRequired');
  await page.setViewportSize({width:320,height:690}); await page.emulateMedia({colorScheme:'light'});
  const notice=page.locator('.vault-notice'); await expect(notice).toContainText('凭据库需要恢复');
  await expect(notice.locator('button')).toHaveCount(0);
  expect(await notice.evaluate(el => el.scrollWidth-el.clientWidth)).toBeLessThanOrEqual(1);
  await page.screenshot({path:info.outputPath('vault-recovery.png')});
  expect(calls).not.toContain('edit_provider'); expect(retries()).toBe(0); expect(errors).toEqual([]);
});


test('connection test model is temporary and handles long choices at 320px', async ({ page }, info) => {
  const long = 'local/' + 'long-model-id'.repeat(9);
  const { button, calls, rows, errors } = await desktop(page, [{ ...fixture, models: [long, 'local/two'], defaultModel: 'local/two' }]);
  await page.setViewportSize({ width: 320, height: 740 }); await page.emulateMedia({ colorScheme: 'light' });
  const row = page.locator('.provider-row'); await row.click();
  const testModel = page.getByRole('combobox', {name: '测试模型'});
  await expect(testModel).toHaveText('local/two'); await button('测试连接').scrollIntoViewIfNeeded();
  await testModel.click(); const option = page.getByRole('option', {name: long, exact: true});
  await option.hover(); await expect(option).toBeInViewport();
  await page.screenshot({path:info.outputPath('test-menu.png'),animations:'disabled'});
  await option.click(); await expect(testModel).toHaveAttribute('title',long);
  await button('测试连接').hover();
  for (const selector of ['.connection-test', '.connection-test .settings-actions', '.connection-test .dropdown']) {
    expect(await page.locator(selector).evaluate(el => el.scrollWidth - el.clientWidth)).toBeLessThanOrEqual(1);
  }
  await page.screenshot({path:info.outputPath('test-narrow.png'),animations:'disabled'});
  await page.keyboard.press('Escape'); await expect(row).toBeFocused(); await row.click();
  await expect(testModel).toHaveText('local/two'); expect(rows()[0]?.defaultModel).toBe('local/two');
  expect(calls.filter(c => ['select_default','select_models','test_provider'].includes(c))).toEqual([]);
  expect(errors).toEqual([]);
});

test('Anthropic models cannot send sampling settings and keep the saved values', async ({ page }, info) => {
  const settings = { displayName: '', contextLength: 200000, maxTokens: 0, temperature: 0.4, topP: 0.9, samplingMode: 'both' as const,
    cacheMode: 'auto' as const, explicitCache: false, reasoningMode: 'passthrough' as const };
  const provider: Provider = { ...fixture, protocol: 'anthropic', hasKey: true, models: ['claude'], defaultModel: 'claude',
    modelDetails: [{ modelId: 'claude', enabled: true, settings }] };
  const { button, rows, errors } = await desktop(page, [provider]);
  await page.locator('.provider-row').click();
  await page.locator('[data-model-id=claude]').getByText('编辑', { exact: true }).click();
  const modal = page.locator('.model-editor'), field = (name: string) => modal.locator(`[name=${name}]`);
  for (const name of ['temperature', 'topP', 'samplingMode']) await expect(field(name)).toBeDisabled();
  await expect(field('samplingMode')).toHaveText('不传采样参数');
  await expect(modal).toContainText('Anthropic 协议不发送温度和 Top P。');
  await field('samplingMode').scrollIntoViewIfNeeded(); await page.screenshot({ path: info.outputPath('sampling.png') });
  await page.setViewportSize({ width: 320, height: 740 }); await page.emulateMedia({ colorScheme: 'light' });
  expect(await modal.evaluate(e => e.scrollWidth - e.clientWidth)).toBeLessThanOrEqual(1);
  await field('samplingMode').scrollIntoViewIfNeeded(); await page.screenshot({ path: info.outputPath('sampling-narrow.png') });
  await field('displayName').fill('Claude'); await button('保存').click(); await expect(modal).toHaveCount(0);
  expect(rows()[0]!.modelDetails?.[0]?.settings).toEqual({ ...settings, displayName: 'Claude' });
  expect(errors).toEqual([]);
});
