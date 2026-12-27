import { expect, test, type Locator, type Page, type TestInfo } from '@playwright/test';
import { languages, translator, type Language } from '../../src/i18n/index.ts';
import { desktop } from './executionDesktop';

const codes = Object.keys(languages) as Language[];
const gear = '.gear-anchor > button';
const picker = '[data-preference=language]';
const labels = {
  'zh-cn': ['输出', '错误', '文件', '发送修改后的消息', '取消重发编辑', '编辑后重发消息'],
  'zh-tw': ['輸出', '錯誤', '檔案', '傳送修改後的訊息', '取消重送編輯', '編輯後重送訊息'],
  en: ['Output', 'Error', 'File', 'Send edited message', 'Cancel resend editing', 'Edit message before resending'],
  ja: ['出力', 'エラー', 'ファイル', '編集したメッセージを送信', '再送信の編集をキャンセル', '再送信するメッセージを編集'],
  ko: ['출력', '오류', '파일', '수정한 메시지 보내기', '다시 보내기 편집 취소', '다시 보낼 메시지 편집'],
  fr: ['Sortie', 'Erreur', 'Fichier', 'Envoyer le message modifié', 'Annuler la modification', 'Modifier le message avant de le renvoyer'],
  de: ['Ausgabe', 'Fehler', 'Datei', 'Bearbeitete Nachricht senden', 'Bearbeitung abbrechen', 'Nachricht vor dem erneuten Senden bearbeiten'],
} as const;

async function shot(info: TestInfo, name: string, target: Locator, mask: Locator[] = []) {
  await info.attach(`z34-${name}.png`, { contentType: 'image/png', body: await target.screenshot({ mask, maskColor: '#808080', animations: 'disabled' }) });
}
async function settings(page: Page) {
  await page.locator(gear).press('Enter');
  const item = page.locator('[data-menu=settings]');
  await expect(item).toBeFocused();
  await page.keyboard.press('Space');
  await expect(page.locator('.settings-dialog')).toBeVisible();
}
async function sample(page: Page) {
  await page.setViewportSize({ width: 1310, height: 920 });
  await page.goto('/');
  await page.locator('.welcome button').press('Enter');
  await page.locator('dialog .dialog-row').first().press('Space');
  const frame = page.frameLocator('iframe');
  await expect(frame.locator('html')).toHaveAttribute('lang', 'zh-cn');
  return frame;
}
async function focused(control: Locator) {
  return control.evaluate(el => el.ownerDocument.activeElement === el);
}

test('Z34 keyboard search replaces its trigger; Escape and explicit close restore the new trigger', async ({ page }) => {
  await sample(page);
  const trigger = page.locator('.history-actions > button');
  await trigger.press('Space');
  await page.keyboard.press('Escape');
  await expect(trigger).toBeFocused();
  for (const key of ['Escape', 'Enter']) {
    await trigger.press('Enter');
    await page.getByRole('button', { name: '搜索记录' }).press('Space');
    const input = page.locator('.history-search input');
    await expect(input).toBeFocused();
    await expect(trigger).toHaveCount(0);
    if (key === 'Escape') await input.press(key);
    else await page.getByRole('button', { name: '关闭搜索' }).press(key);
    await expect(trigger).toBeVisible();
    expect.soft(await focused(trigger)).toBe(true);
  }
});

test('R-L1 history actions return focus at dismissal, never on a late receipt', async ({ page }, info) => {
  const { errors, calls } = await desktop(page);
  await page.evaluate(() => {
    const api = Reflect.get(window, '__TAURI_INTERNALS__'), original = api.invoke;
    api.invoke = (cmd: string, args: unknown) => {
      if (cmd !== 'export_history') return original(cmd, args);
      return new Promise<boolean>(resolve => {
        Reflect.set(window, 'finishAction', () => {
          Reflect.deleteProperty(window, 'finishAction');
          resolve(true);
        });
      });
    };
  });
  const trigger = page.locator('.history-actions > button');
  for (const key of ['Enter','Space']) {
    await trigger.press('Enter');
    const action = page.getByRole('button', { name: '导出 Markdown', exact: true });
    await action.hover(); await action.focus();
    if (key === 'Enter') await shot(info, 'rl1-history', page.locator('.history-menu'));
    await page.keyboard.press(key);
    await expect(trigger).toHaveAttribute('aria-expanded','false');
    expect.soft(await focused(trigger)).toBe(true);
    await page.locator(gear).focus();
    await page.evaluate(() => Reflect.get(window, 'finishAction')());
    await expect(page.locator('.layout-notice [role=status]')).toContainText('已导出');
    await expect(page.locator(gear)).toBeFocused();
  }
  expect(await calls()).toHaveLength(0); expect(errors).toEqual([]);
});

test('Z34 nested settings: keyboard cancel, Escape, submit and removal of the focused row', async ({ page }, info) => {
  await sample(page);
  await settings(page);
  await page.locator('[data-category=providers]').press('Space');
  await page.locator('[data-launch=first]').press('Enter');
  await page.locator('[name=name]').fill('Local');
  for (const value of ['one','two']) {
    await page.locator('[name=modelId]').fill(value);
    await page.locator('[name=modelId]').press('Enter');
  }
  await page.locator('.provider-form button[type=submit]').press('Space');
  const provider = page.locator('.provider-row');
  await expect(provider).toBeFocused();
  await page.keyboard.press('Enter');
  const item = page.locator('[data-model-id=one]');
  const edit = item.locator('.settings-actions button').first();
  const dialog = page.locator('.model-editor');
  const save = dialog.locator('[type=submit]');
  const states: boolean[] = [];
  for (const key of ['escape','cancel','save']) {
    await edit.press('Enter');
    await expect(page.locator('dialog[open]')).toHaveCount(2);
    const field = dialog.locator('[name=displayName]');
    await expect(field).toBeFocused();
    await page.keyboard.press('Tab'); await page.keyboard.press('Shift+Tab');
    await expect(field).toBeFocused();
    await field.fill(key);
    if (key === 'escape') await page.keyboard.press('Escape');
    else if (key === 'cancel') await dialog.locator('.settings-actions button[type=button]').press('Space');
    else await save.press('Enter');
    await expect(dialog).toHaveCount(0);
    await expect(page.locator('.settings-dialog')).toBeVisible();
    states.push(await focused(edit));
    if (key === 'save') await expect(item).toContainText(key);
    else await expect(item).not.toContainText(key);
  }
  await item.locator('.catalog-danger').press('Space');
  await expect(dialog.locator('.settings-actions button[type=button]')).toBeFocused();
  await shot(info, 'nested', dialog);
  await save.press('Enter');
  await expect(item).toHaveCount(0);
  const add = page.locator('.catalog-footer button');
  states.push(await focused(add));
  await shot(info, 'removed', page.locator('.provider-details'));
  await info.attach('metrics', { body: JSON.stringify({ states }), contentType:'application/json' });
  expect.soft(states).toEqual([true,true,true,true]);
  await page.locator('.provider-details .catalog-danger').first().press('Enter');
  await save.press('Space'); await expect(provider).toHaveCount(0);
  await expect.soft(page.locator('[data-launch=first]')).toBeFocused({timeout:1000});
  await page.keyboard.press('Escape'); await expect(page.locator(gear)).toBeFocused();
});

test('R-L1 sampling follows the seven settings locales without translating saved values', async ({page}, info) => {
  await sample(page); await settings(page);
  const reference = page.locator('.settings-content .settings-switch').first();
  await reference.hover();
  const size = (control: Locator) => control.evaluate(el => [el.clientWidth, el.clientHeight, getComputedStyle(el).borderRadius]);
  const referenceSize = await size(reference);
  await shot(info,'rl1-reference',reference.locator('..'));
  await page.locator('[data-category=providers]').press('Enter');
  await page.locator('[data-launch=first]').press('Enter');
  await page.locator('[name=name]').fill('Local');
  // Anthropic models never send sampling, so their list is disabled.
  await page.locator('[name=protocol]').click(); await page.locator('.provider-form [data-value=v1-response]').click();
  await page.locator('[name=modelId]').fill('local-' + 'model'.repeat(24));
  await page.locator('[name=modelId]').press('Enter');
  await page.locator('.provider-form button[type=submit]').press('Space');
  // Wait for the save receipt and list restoration before changing settings sections.
  await expect(page.locator('.provider-row')).toBeFocused();
  const editor = page.locator('.model-editor'), mode = editor.locator('[name=samplingMode]');
  const values = ['both', 'temperature', 'top_p', 'none'];
  let saved = 'temperature';
  for (const [i,code] of codes.entries()) {
    const t = translator(code);
    await page.locator('[data-category=general]').press('Enter');
    await page.locator(picker).selectOption(code);
    await expect(page.locator('html')).toHaveAttribute('lang',code);
    await page.locator('[data-category=providers]').press('Enter');
    const provider = page.locator('.provider-row');
    await expect(provider).toBeVisible(); await provider.press('Enter');
    const enabled = page.locator('.catalog-identity .settings-switch');
    await expect(enabled).toHaveAccessibleName(t('启用供应商'));
    expect(await size(enabled)).toEqual(referenceSize);
    await page.locator('.catalog-table .settings-actions button').first().press('Space');
    await expect(mode).toHaveAttribute('value',saved);
    await expect(mode).toHaveAccessibleName(t('采样模式'));
    await expect(editor.locator('[name=temperature]')).toHaveAccessibleName(t('温度'));
    await expect(editor.locator('[name=topP]')).toHaveAccessibleName(t('核采样（Top P）'));
    const options = editor.getByRole('option');
    for (const [width,theme] of [[320,'light'],[1310,'dark']] as const) {
      await page.setViewportSize({width,height:940}); await page.emulateMedia({colorScheme:theme});
      await mode.hover(); await mode.press('Enter');
      await expect(options).toHaveCount(4);
      expect(await options.evaluateAll(nodes => nodes.map(n => n.getAttribute('data-value')))).toEqual(values);
      const text = await options.allTextContents();
      expect.soft(text).toEqual([t('温度和 Top P'),t('仅温度'),t('仅 Top P'),t('不传采样参数')]);
      await options.last().hover(); await expect(editor.getByRole('listbox')).toBeInViewport({ratio:1});
      expect(await editor.evaluate(el => Math.max(...[el,el.querySelector('[role=listbox]')!].map(n=>n.scrollWidth-n.clientWidth)))).toBeLessThanOrEqual(1);
      if (code === 'fr') await shot(info, `rl1-options-${width}`, editor.getByRole('listbox'));
      await mode.press('Escape'); await expect(mode).toBeFocused();
    }
    await mode.press('Home');
    for (let n=0; n<i%4; n++) await mode.press('ArrowDown');
    await mode.press('Enter'); saved = values[i%4]!;
    await editor.locator('button[type=submit]').press('Enter'); await expect(editor).toHaveCount(0);
  }
});

// The offline sample has a visible editor, but it is not a native submit or replay port.
test('Z34 sample resend labels, unsent edits and return focus follow live language changes', async ({ page }, info) => {
  const chat = await sample(page);
  const draft = chat.locator('[data-role=composer]');
  await draft.fill('sample'); await draft.press('Enter');
  const row = chat.locator('[data-role=user]');
  await row.hover();
  const trigger = row.locator('.userMessageActions_07S1Yg .userMessageActionBtn_07S1Yg');
  await trigger.press('Enter');
  const editor = row.locator('textarea');
  await expect(editor).toBeFocused();
  await editor.fill('edit');
  await editor.evaluate((el: HTMLTextAreaElement) => { el.dataset.origin = 'sample'; el.setSelectionRange(1, 3, 'backward'); });
  const buttons = row.locator('.userMessageResendToolbar_07S1Yg button');
  const states = [];
  for (const code of [...codes.slice(1),codes[0]!]) {
    await settings(page); await page.locator(picker).selectOption(code);
    await expect(chat.locator('html')).toHaveAttribute('lang', code);
    await page.keyboard.press('Escape');
    const kept = await editor.count() === 1 && await editor.evaluate((el: HTMLTextAreaElement) => el.dataset.origin === 'sample' && el.value === 'edit' && el.selectionStart === 1 && el.selectionEnd === 3 && el.selectionDirection === 'backward');
    // Observe the accessible names even when a regression dropped the old editor.
    if (!await editor.count()) await trigger.press('Enter');
    await expect(editor).toBeVisible();
    const actual = await buttons.evaluateAll(els => els.map(el => el.getAttribute('aria-label') === el.getAttribute('title') ? el.getAttribute('title') : null));
    actual.push(await editor.getAttribute('aria-label') || '');
    states.push({code, kept, translated: JSON.stringify(actual) === JSON.stringify(labels[code].slice(3))});
    if (code === 'fr') await shot(info, 'resend', row, [editor]);
  }
  await editor.press('Escape'); await expect(trigger).toBeVisible();
  const escaped = await focused(trigger);
  await trigger.press('Space'); await buttons.last().press('Space');
  await expect(trigger).toBeVisible();
  const cancelled = await focused(trigger);
  await info.attach('metrics', { body: JSON.stringify({ states, escaped, cancelled }), contentType: 'application/json' });
  expect.soft(states.every(s => s.kept)).toBe(true);
  expect.soft(states.every(s => s.translated)).toBe(true);
  expect.soft(escaped && cancelled).toBe(true);
  await expect(row).toHaveCount(1); await expect(row).toHaveText('sample');
});

test('Z34 delayed prompt focus must not displace a newer keyboard target', async ({page}) => {
  await page.clock.install();
  const {chat,submit,push,calls} = await desktop(page);
  await submit();
  await page.clock.pauseAt(new Date(await page.evaluate(() => Date.now()+1000)));
  await push({type:'question',requestId:'later',questions:[{question:'sample',options:[]}]});
  await expect(chat.locator('.ask-modal')).toBeVisible();
  await page.locator(gear).focus();
  await page.keyboard.press('Enter');
  await page.clock.runFor(100);
  await expect(page.locator('[data-menu=settings]')).toBeFocused();
  await page.keyboard.press('Escape');
  await push({type:'closed',requestId:'later',resolution:'expired'});
  await expect(page.locator(gear)).toBeFocused();
  expect((await calls()).map(c=>c.command)).toEqual(['submit_execution','watch_execution']);
});

test('Z34 live prompt copy, pending permission and original selections survive switching; no action is replayed', async ({ page }, info) => {
  const { chat, submit, input, push, action, calls } = await desktop(page, 'zh-cn');
  await page.setViewportSize({width:1310,height:940});
  await page.evaluate(() => {
    const api = Reflect.get(window, '__TAURI_INTERNALS__'), original = api.invoke;
    api.invoke = (cmd: string, args: unknown) => cmd === 'save_preferences' ? Promise.resolve() : original(cmd,args);
  });
  await submit(); await input.fill('sample');
  await input.evaluate((el: HTMLTextAreaElement) => { el.dataset.origin = 'draft'; el.setSelectionRange(1,4,'backward'); });
  const task = chat.locator('[data-state=running]');
  const identity = await task.getAttribute('data-item-id');
  const state = () => page.evaluate(async () => {
    const api = Reflect.get(window,'__TAURI_INTERNALS__');
    const {queue,queuePending} = await api.invoke('load_area',{chatArea:'main'});
    return {version:queue.version,count:queue.items.length,pending:!!queuePending};
  });
  const before = await state();
  const dialog = chat.locator('.ask-modal-overlay'), field = dialog.locator('textarea');
  const states = [];
  const placeholders = new Set<string | null>();
  for (const permission of [false,true]) {
    if (permission) await push({type:'permission',requestId:'p',name:'Read',input:{}});
    else await push({type:'question',requestId:'q',questions:[{question:'sample',options:[{label:'A'}]}]});
    await expect(permission ? dialog : field).toBeFocused();
    await dialog.locator('.ask-modal__option').first().press('Space');
    if (!permission) {
      await field.fill('edit');
      await field.evaluate((el: HTMLTextAreaElement) => { el.dataset.origin='reply'; el.setSelectionRange(0,2); });
      await action('reject'); await dialog.locator('.ask-modal__btn--primary').press('Enter');
      await expect(dialog.getByRole('alert')).toBeVisible();
    }
    await settings(page);
    for (const code of [...codes.slice(1),codes[0]!]) {
      await page.locator(picker).selectOption(code);
      await expect(chat.locator('html')).toHaveAttribute('lang',code);
      const t = translator(code);
      await expect(task).toHaveAttribute('data-item-id',identity!);
      await expect(dialog.locator('.is-selected')).toHaveCount(1);
      expect(await input.evaluate((el: HTMLTextAreaElement) => el.dataset.origin==='draft' && el.value==='sample' && el.selectionStart===1 && el.selectionEnd===4 && el.selectionDirection==='backward')).toBe(true);
      if (permission) {
        const options = await dialog.locator('.ask-modal__option-label').allTextContents();
        states.push({code, options:options[0]===t('拒绝') && options[1]===t('允许'), title:await dialog.locator('.ask-modal__chip').textContent()===t('等待授权')});
      } else {
        expect(await field.evaluate((el: HTMLTextAreaElement) => el.dataset.origin==='reply' && el.value==='edit' && el.selectionStart===0 && el.selectionEnd===2)).toBe(true);
        const label = await dialog.locator('.ask-modal__custom-label').textContent();
        await expect(field).toHaveAttribute('placeholder', /.+/);
        placeholders.add(await field.getAttribute('placeholder'));
        states.push({code, name:await field.getAttribute('aria-label')===label, alert:await dialog.getByRole('alert').textContent()===t('操作尚未完成。记录已保留，请核对任务结果。')});
      }
    }
    await page.keyboard.press('Escape'); await expect(page.locator(gear)).toBeFocused();
    await push({type:'closed',requestId:permission?'p':'q',resolution:'expired'});
    await expect(dialog).toHaveCount(0); await expect(page.locator(gear)).toBeFocused();
  }
  const after = await state();
  await info.attach('metrics',{body:JSON.stringify({states,before,after}),contentType:'application/json'});
  expect(after).toEqual(before);
  expect(placeholders.size).toBe(7);
  expect((await calls()).map(c=>c.command)).toEqual(['submit_execution','watch_execution','answer_execution']);
  expect(states.every(s => !Object.values(s).includes(false))).toBe(true);

  // A relabelled denial must still use the original index. Changing languages is not an action.
  await push({type:'permission',requestId:'deny',name:'Read',input:{}});
  await expect(dialog).toBeFocused();
  await dialog.getByRole('button',{name:'拒绝'}).press('Enter');
  await settings(page); await page.locator(picker).selectOption('fr');
  await page.keyboard.press('Escape');
  await expect.soft(dialog.locator('.is-selected')).toHaveAccessibleName(translator('fr')('拒绝'),{timeout:1000});
  await expect.soft(dialog.locator('.is-selected')).toHaveAttribute('aria-pressed','true',{timeout:1000});
  await expect.soft(dialog.locator('.ask-modal__option').last()).toHaveAttribute('aria-pressed','false',{timeout:1000});
  await expect(dialog.locator('.is-selected')).toHaveText(translator('fr')('拒绝'));
  expect(await calls()).toHaveLength(3);
  await dialog.locator('.ask-modal__btn--primary').press('Space');
  await expect(dialog).toHaveCount(0);
  expect((await calls()).filter(m=>m.command==='answer_execution').map(m=>m.args.decision.action)).toEqual(['respond','deny']);
});

test('R-L1 expanded tool details follow live language, preserving input and protocol names', async ({page},info) => {
  const {chat,submit,push,calls,errors} = await desktop(page,'zh-cn');
  await page.evaluate(() => {
    const api = Reflect.get(window, '__TAURI_INTERNALS__'), original = api.invoke;
    api.invoke = (cmd:string, args:unknown) => cmd === 'save_preferences' ? Promise.resolve() : original(cmd,args);
  });
  const tools = [
    ['Bash',{description:'sample',timeout:5,run_in_background:true}],
    ['Edit',{file_path:'sample.txt',replace_all:true}],
    ['Write',{file_path:'sample.txt',content:'one\ntwo'}],
    ['NotebookEdit',{notebook_path:'sample.ipynb',cell_id:'x',cell_type:'code',edit_mode:'insert',new_source:'x'.repeat(320)}],
    ['WebSearch',{query:'sample',allowed_domains:['a.invalid'],blocked_domains:['b.invalid']}],
    ['WebFetch',{url:'https://a.invalid',prompt:'sample'}],
    ['AskUserQuestion',{questions:[{options:[]}]}],
    ['Lookup',{sample:'mode'}],
  ] as const;
  await submit();
  for (const [segment,[name,input]] of tools.entries()) {
    await push({type:'tool',id:String(segment),segment,name,input});
    await push({type:'toolResult',id:String(segment),segment,failed:false,content:'sample'});
  }
  // Agent detail is intentionally hidden, not a translation entry point.
  await push({type:'tool',id:'hidden',segment:tools.length,name:'Agent',input:{}});
  await push({type:'toolResult',id:'hidden',segment:tools.length,failed:false,content:'sample'});
  const toggles = chat.locator('.toolSummary_ZUQaOA');
  await expect(toggles).toHaveCount(tools.length);
  for (const toggle of await toggles.all()) { await toggle.hover(); await toggle.press('Space'); }
  const expected = {'zh-cn':['说明','超时','模式','后台运行','2 行'],'zh-tw':['說明','逾時','模式','背景執行','2 行'],
    en:['Description','Timeout','Mode','Background','2 lines'],ja:['説明','タイムアウト','モード','バックグラウンド','2 行'],
    ko:['설명','제한 시간','모드','백그라운드','2줄'],fr:['Description','Délai','Mode','Arrière-plan','2 lignes'],de:['Beschreibung','Zeitlimit','Modus','Hintergrund','2 Zeilen']};
  const distinct = new Set();
  for (const code of [...codes.slice(1),codes[0]!]) {
    await page.setViewportSize({width:1310,height:960}); await settings(page);
    await page.locator(picker).selectOption(code); await expect(chat.locator('html')).toHaveAttribute('lang',code);
    await page.keyboard.press('Escape'); await expect(page.locator(gear)).toBeFocused();
    await expect(chat.locator('.toolSummary_ZUQaOA[aria-expanded=true]')).toHaveCount(tools.length);
    const names = await chat.locator('[data-tool-name]').evaluateAll(nodes=>nodes.map(el=>el.getAttribute('data-tool-name')));
    expect(names).toEqual(tools.map(([name])=>name));
    const texts = await chat.locator('.toolBodyRowLabel_ZUQaOA').allTextContents();
    distinct.add(texts.join('|'));
    const [desc,timeout,mode,bg,count] = expected[code];
    expect(texts).toHaveLength(20);
    expect.soft(texts.slice(1,4)).toEqual([desc,timeout,mode]);
    expect.soft(texts.some(s=>/^(desc|timeout|mode|size|preview|notebook|cell_id|cell_type|edit_mode|new_source|url|query|prompt|allowed|blocked|agent|model|isolation|input)$/.test(s))).toBe(false);
    const values = await chat.locator('.toolBodyRowContent_ZUQaOA').allTextContents();
    expect.soft(values.includes(bg!) && values.includes(count!)).toBe(true);
    expect(values.includes('insert') && values.includes('code')).toBe(true);
    expect.soft(await chat.locator('.toolAskQuestionHeader_ZUQaOA').textContent()).not.toBe('Q1');
    await expect(chat.locator('[data-tool-name=Agent]')).toHaveCount(0);
    expect(JSON.parse(values.at(-1)!).sample === 'mode').toBe(true);
    for (const [width,theme] of [[320,'light'],[1310,'dark']] as const) {
      await page.setViewportSize({width,height:960}); await page.emulateMedia({colorScheme:theme});
      await expect(chat.locator('html')).toHaveAttribute('data-theme',theme);
      await toggles.nth(3).hover();
      const grids = chat.locator('.toolBodyGrid_ZUQaOA');
      expect.soft(await grids.evaluateAll(nodes=>Math.max(...nodes.map(el=>el.scrollWidth-el.clientWidth)))).toBeLessThanOrEqual(1);
      if (code === 'de') await shot(info,`rl1-tool-${width}`,chat.locator('[data-tool-name=NotebookEdit]'),[chat.locator('.toolBodyRowContent_ZUQaOA')]);
    }
  }
  expect.soft(distinct.size).toBe(7);
  await toggles.first().press('Enter'); await expect(toggles.first()).toHaveAttribute('aria-expanded','false');
  expect((await calls()).map(c=>c.command)).toEqual(['submit_execution','watch_execution']); expect(errors).toEqual([]);
});

test('Z34 overview of the cache dialog and keyboard focus after confirmation', async ({page}) => {
  const {chat, submit, push, calls} = await desktop(page);
  await submit(); await push({type:'text',segment:0,delta:'sample'});
  await push({type:'usage',input:13,output:7,cached:2,cacheWrite:null});
  await push({type:'terminal',outcome:'succeeded'});
  const trigger = chat.locator('.assistantUsageFooter_07S1Yg button');
  await trigger.press('Enter');
  const modal = chat.locator('[data-role=cache-solution-dialog]');
  await expect(modal).toBeVisible();
  await expect.soft(modal).toHaveAccessibleName(await modal.locator('h2').innerText(),{timeout:1000});
  await page.keyboard.press('Escape'); await expect(trigger).toBeFocused();
  expect((await calls()).map(c=>c.command)).toEqual(['submit_execution','watch_execution']);
});

for (const code of codes) test(`Z34 desktop prompt, keyboard, tool labels and error layout ${code}`, async ({ page }, info) => {
  const { chat, input, submit, calls, push, action, errors } = await desktop(page, code);
  const root = chat.locator('[data-chat-view]');
  const trigger = chat.locator('[data-role=composer-normal-chip]');
  await trigger.press('Enter');
  const modal = chat.locator('[data-role=model-picker]');
  await expect(modal).toBeVisible(); await expect(modal).toHaveAccessibleName(/.+/);
  await page.keyboard.press('Escape'); await expect(trigger).toBeFocused();
  await trigger.press('Space'); await modal.locator('.model-picker__cancel').press('Enter');
  await expect(trigger).toBeFocused();
  await submit();
  await expect(chat.locator('[data-role=user]')).toHaveCount(1);
  await expect(chat.locator('.userMessageActions_07S1Yg')).toHaveCount(0);
  const copy = chat.locator('[data-role=user] .user-message-copy');
  const copyNames = { 'zh-cn':'复制','zh-tw':'複製',en:'Copy',ja:'コピー',ko:'복사',fr:'Copier',de:'Kopieren' };
  await expect(copy).toHaveAccessibleName(copyNames[code]);
  await copy.press('Enter');
  await expect.poll(()=>page.evaluate(()=>Reflect.get(window,'probe').copied)).toBe('测试任务');
  const task = chat.locator('[data-state=running]');
  const identity = await task.getAttribute('data-item-id');
  const stats = [];
  for (const segment of [0,1]) {
    await push({ type: 'tool', id: String(segment), segment, name: 'Read', input: {file_path:'sample.txt'} });
    await push({ type: 'toolResult', id: String(segment), segment, failed: !!segment, content: 'sample' });
    const toggle = chat.locator('.toolSummary_ZUQaOA').nth(segment);
    await toggle.hover(); await toggle.press(segment ? 'Enter' : 'Space');
    await expect(toggle).toHaveAttribute('aria-expanded','true');
  }
  const results = chat.locator('.toolResultLabel_ZUQaOA');
  await expect(results.last()).toBeVisible();
  expect.soft(await results.allTextContents()).toEqual(labels[code].slice(0,2));
  expect.soft(await chat.locator('.toolBodyRowLabel_ZUQaOA').allTextContents()).toEqual([labels[code][2], labels[code][2]]);
  if (code==='de' || code==='fr') await shot(info,`tool-${code}`,chat.locator('[data-tool-status=failed]'),[chat.locator('.toolResultPre_ZUQaOA')]);
  await input.fill('sample');
  await input.evaluate((el: HTMLTextAreaElement) => { el.dataset.origin = 'draft'; el.setSelectionRange(1, 4, 'backward'); });
  await push({ type:'question', requestId:'sample', questions:[{header:'A'.repeat(80),question:'B'.repeat(80),options:[]}] });
  const dialog = chat.locator('.ask-modal-overlay'), field = dialog.locator('textarea');
  const confirm = dialog.locator('.ask-modal__btn--primary');
  await expect(field).toBeFocused(); await expect(confirm).toBeDisabled();
  await field.press('Escape'); await expect(dialog).toBeVisible();
  await field.fill('sample');
  await action('reject'); await confirm.press('Enter');
  const alert = dialog.getByRole('alert');
  await expect(alert).toHaveText(translator(code)('操作尚未完成。记录已保留，请核对任务结果。'));
  const rejectedFocus = await dialog.evaluate(el => el.contains(el.ownerDocument.activeElement));
  for (const width of [760,320]) for (const theme of ['light','dark'] as const) {
    await page.setViewportSize({width:width===760?1310:320,height:960}); await page.emulateMedia({colorScheme: theme});
    await expect(chat.locator('html')).toHaveAttribute('lang',code);
    await expect(chat.locator('html')).toHaveAttribute('data-theme',theme);
    await expect.poll(() => root.evaluate(el => el.clientWidth)).toBe(width);
    await confirm.hover();
    for (const control of await dialog.locator('button').all()) await expect(control).toBeInViewport({ ratio: 1 });
    const metrics = await dialog.evaluate(el => {
      const title = el.querySelector('h2')!, footer = el.querySelector('.ask-modal__footer')!;
      const error = footer.querySelector('[role=alert]')!, question = el.querySelector('.ask-modal__chip')!;
      const elements = [el.ownerDocument.documentElement, el, ...el.querySelectorAll('.ask-modal,.ask-modal__body,.ask-modal__footer,[role=alert],.ask-modal__chip')];
      return { overflow: Math.max(...elements.map(n=>n.scrollWidth-n.clientWidth)), font: getComputedStyle(title).fontSize,
        align: Math.round(title.getBoundingClientRect().left-error.getBoundingClientRect().left), padding: getComputedStyle(footer).padding,
        errorHeight:error.clientHeight, titleHeight:question.clientHeight, buttons:footer.querySelectorAll('button').length };
    });
    const outer = await page.locator('html').evaluate(el => el.scrollWidth-el.clientWidth);
    expect.soft(Math.max(outer,metrics.overflow)).toBeLessThanOrEqual(1);
    stats.push({width,theme,outer,...metrics});
    if (['de','fr'].includes(code)) await shot(info,`prompt-${code}-${width}-${theme}`,dialog.locator('.ask-modal'),[field,dialog.locator('.ask-modal__body')]);
  }
  expect.soft(rejectedFocus).toBe(true);
  const titled = await dialog.evaluate(el => el.getAttribute('aria-label') === el.querySelector('h2')?.textContent || el.ownerDocument.getElementById(el.getAttribute('aria-labelledby') || '') === el.querySelector('h2'));
  expect.soft(titled).toBe(true);
  await expect(field).toHaveValue('sample');
  await expect(task).toHaveAttribute('data-item-id',identity!);
  await expect(input).toHaveValue('sample');
  await dialog.locator('.ask-modal__btn--cancel').press('Space');
  await expect(dialog).toHaveCount(0);
  const returned = await focused(input);
  expect.soft(returned).toBe(true);
  const ipc = (await calls()).map(m=>m.command);
  expect(ipc).toEqual(['submit_execution','watch_execution','answer_execution','answer_execution']);
  await info.attach('metrics', {body:JSON.stringify({code,stats,titled,rejectedFocus,returned,ipc:ipc.length}),contentType:'application/json'});
  expect(errors).toEqual([]);
});

test('Z46 desktop cache help during a live turn preserves the compaction tooltip', async ({page}, info) => {
  const { chat, input, send, submit, push, stop, calls, errors } = await desktop(page, 'zh-cn');
  // A saved low-hit reply remains available while the next execution is active.
  await page.evaluate(() => {
    const api = Reflect.get(window, '__TAURI_INTERNALS__'), invoke = api.invoke;
    api.invoke = async (cmd: string, args: any) => {
      const result = await invoke(cmd, args);
      if (cmd === 'runtime_states') return result.map((state: object) => ({...state, contextTokens: 5000, contextLimit: 20000, compactAt: 18000}));
      if (cmd !== 'load_area' || args.chatArea !== 'main') return result;
      return { ...result, messages: [{ id: 'previous', role: 'assistant', createdAt: 1,
        segments: [{ kind: 'text', id: 'body', text: 'A' }], usage: { input: 15, output: 4, cached: 1, cacheWrite: 0 } }, ...result.messages] };
    };
  });
  await page.locator('[data-area=parallel]').click(); await expect(chat.locator('[data-cli-input]')).toHaveCount(0);
  await page.locator('[data-area=main]').click();
  const trigger = chat.locator('[data-id=previous] .assistantUsageFooter_07S1Yg button');
  await expect(trigger).toBeVisible(); await submit(); await input.fill('next\ndraft');
  await expect(stop).toBeEnabled();
  const modal = chat.locator('[data-role=cache-solution-dialog]'), close = modal.locator('[data-role=cache-solution-close]');
  const meter = chat.locator('[data-role=token-meter]'), compact = chat.locator('[data-role=token-meter-compact]');
  // The runtime snapshot can follow the history read. Observe it before sampling either state.
  await expect(meter).toContainText('25.0%'); await expect(meter).toHaveClass(/is-estimated/);
  for (const busy of [false, true]) {
    if (busy) await push({ type: 'compacting' });
    const title = busy ? '正在压缩上下文…' : '发送消息';
    await expect(send).toHaveAttribute('title', title); await expect(send).toBeEnabled({ enabled: !busy });
    await expect(input).toBeEnabled({ enabled: !busy }); await expect(compact).toBeDisabled();
    if (busy) {
      await expect(meter).toHaveText(title); await expect(meter).toHaveAttribute('title', '原生摘要完成后在原会话继续');
      await chat.locator('[data-role=composer-shell]').screenshot({ path: info.outputPath('compacting.png'), animations: 'disabled' });
    }
    await trigger.hover(); await trigger.press('Enter'); await expect(close).toBeFocused();
    expect.soft(await send.getAttribute('title')).toBe(title);
    await expect(send).toHaveAttribute('aria-label', '发送消息'); await expect(send).toHaveAttribute('data-mode','send');
    await expect(compact).toHaveText('压缩对话'); await expect(compact).toBeDisabled();
    await expect(input).toBeEnabled({ enabled: !busy }); await expect(send).toBeEnabled({ enabled: !busy });
    await expect(meter).toHaveClass(/is-estimated/);
    if (busy) await expect(meter).toHaveText(title);
    else await expect(meter).toContainText('25.0%');
    await expect(modal.locator('[data-role=cache-solution-steps]')).toContainText('本次响应使用的模型');
    await close.press(busy ? 'Enter' : 'Escape'); await expect(trigger).toBeFocused();
    expect.soft(await send.getAttribute('title')).toBe(title);
    await expect(input).toHaveValue('next\ndraft'); await expect(stop).toBeEnabled();
  }
  await push({ type: 'compacted', before: 5000, after: 1500 });
  await expect(send).toHaveAttribute('title', '发送消息'); await expect(send).toBeEnabled();
  await push({ type: 'text', segment: 0, delta: 'B' });
  await push({ type: 'usage', input: 15, output: 4, cached: 1, cacheWrite: 0 });
  await push({ type: 'terminal', outcome: 'succeeded' }); await expect(stop).toHaveCount(0);
  await expect(chat.locator('.assistantUsageFooter_07S1Yg[data-segment-id=cli-usage] button')).toHaveCount(2);
  expect((await calls()).map(c => c.command)).toEqual(['submit_execution','watch_execution']);
  expect(errors).toEqual([]);
});
