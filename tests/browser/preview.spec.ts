import { expect, test, type Page } from '@playwright/test';
import { readFile } from 'node:fs/promises';
import { widen } from './dockPanel';

/** Drive the real React/iframe controls with an IPC recorder; never treat this as native WebView evidence. */
async function shell(page: Page) {
  const errors: string[] = [];
  page.on('pageerror', e => errors.push(e.message));
  await page.addInitScript(() => {
    if (window !== top) return;
    const ids = [crypto.randomUUID(), crypto.randomUUID()];
    const actions: any[] = [];
    let session = '', project = '', width = 0, hidden = false, clicked = false;
    const token = '1'.repeat(32), target = '2'.repeat(24);
    Object.assign(window, { isTauri: true, previewCalls: actions, __TAURI_INTERNALS__: {
      transformCallback: () => 1, unregisterCallback: () => {},
      /** Reject wrong owners and operations while folded. No test website receives this object. */
      async invoke(command: string, args: any) {
        if (command === 'list_projects') return ids.map((projectId, i) => ({projectId, state:'open', displayName: i ? '山间网站' : '河畔网站', path: `/demo/${i}/site`}));
        if (command === 'load_preferences') return null;
        if (command === 'list_providers' || command === 'runtime_states') return [];
        if (command === 'load_area') return { ...args, state: 'open', messages: [], draft: {text:'', attachments:[]}, queue:{queueId:crypto.randomUUID(), version:1, paused:null, items:[]} };
        if (command !== 'preview_action') throw 'unexpected';
        const { scope, action } = args;
        actions.push({ ...scope, ...action });
        if (action.path === 'missing.html') throw 'unavailable';
        if (action.path?.includes('://')) throw 'address';
        if (action.kind === 'open') {
          if (session) throw 'stale';
          session = scope.sessionId; project = scope.projectId;
        }
        if (session !== scope.sessionId || project !== scope.projectId) throw 'stale';
        if (action.kind === 'close') { session = ''; return; }
        if (action.kind === 'hide') { hidden = true; return; }
        if (action.bounds) { width = action.bounds.width; hidden = false; return; }
        if (hidden) throw 'hidden';
        if (action.kind === 'click') {
          if (action.page !== token || action.target !== target) throw 'stale';
          clicked = true; return {clicked:true, page:token};
        }
        if (action.kind === 'read') return {page:token, path:'/index.html', width, title:'Field Notes',
          text: clicked ? 'Trails · Packing checklist' : 'Weekend walks', errors:['fixture <script>not HTML</script>'], controls:[{name:'Menu',target}]};
        if (action.kind === 'capture') throw 'capture';
      },
    } });
  });
  await page.setViewportSize({width:1460,height:850});
  await page.goto('/');
  // The file toolbar no longer launches this panel. Seed an already-open tab in this
  // isolated Vite test page so the preview lifecycle is still exercised independently.
  await page.locator('[data-area=main]').first().waitFor();
  await page.evaluate(async () => {
    const module = '/src/shell/dock/model.ts';
    const { emptyDock } = await import(module);
    emptyDock.tabs = [{id:'preview'}];
  });
  await page.locator('[data-area=main]').first().click();
  const draft = page.frameLocator('iframe').locator('[data-role=composer]');
  await draft.fill('保留草稿和选区'); await draft.evaluate((e:HTMLTextAreaElement) => e.setSelectionRange(2,4));
  const panel = page.locator('.page-preview');
  const button = (name:string) => panel.getByRole('button', {name,exact:true});
  const calls = () => page.evaluate(() => Reflect.get(window,'previewCalls') as any[]);
  const toggle = page.getByRole('tab',{name:'浏览器预览',exact:true});
  await toggle.hover(); await toggle.click(); await expect(panel).toBeVisible();
  await page.evaluate(async () => {
    const module = '/src/shell/dock/model.ts';
    (await import(module)).emptyDock.tabs = [];
  });
  return {draft,panel,button,calls,errors};
}

test('Preview panel: picked code stays literal and invalid text is rejected', async ({page}) => {
  const {panel, errors, calls} = await shell(page);
  const code = '<script>throw new Error("never run")</script>\n<h1>River walks</h1>';
  const picker = panel.locator('.source-preview input');
  await picker.setInputFiles({ name: 'site.html', mimeType: 'text/html', buffer: Buffer.from(code) });
  await expect(panel.locator('.source-preview pre')).toHaveText(code);
  await expect(panel.locator('.source-preview script')).toHaveCount(0);
  await picker.setInputFiles({ name: 'binary.txt', mimeType: 'text/plain', buffer: Buffer.from([0xff,0xff]) });
  await expect(panel.locator('.source-preview [role=alert]')).toBeVisible();
  expect(await calls()).toEqual([]); expect(errors).toEqual([]);
});

test('Preview shell: bound geometry, navigation, hide, resume, project change and draft', async ({page},info) => {
  const {draft,panel,button,calls,errors} = await shell(page);
  expect(await calls()).toEqual([]);
  await button('打开网页').hover();
  if (info.project.name==='chromium') await page.screenshot({path:info.outputPath('entry.png')});
  await button('打开网页').click();
  await widen(page);
  await expect.poll(async () => (await calls()).at(-1)?.bounds?.width).toBeGreaterThan(640);
  await button('手机宽度').click();
  await expect.poll(async () => (await calls()).at(-1)?.bounds?.width).toBe(360);
  await button('读取页面').click(); await expect(panel).toContainText('Weekend walks');
  await expect(panel.locator('.preview-output script')).toHaveCount(0);
  await button('点击：Menu').hover(); await button('点击：Menu').click(); await expect(panel).toContainText('Packing checklist');
  await expect(panel).toContainText('控制台错误 (1)');
  await button('截图').click(); await expect(panel.getByRole('alert')).toContainText('未取得');
  await panel.getByRole('textbox').fill('other.html'); await button('打开网页').click();
  for (const name of ['后退','前进','刷新']) await button(name).click();
  await page.getByRole('button',{name:'收起右栏'}).click(); await expect(panel).toBeHidden();
  await expect.poll(async () => (await calls()).at(-1)?.kind).toBe('hide');
  await expect(draft).toHaveValue('保留草稿和选区');
  expect(await draft.evaluate((e:HTMLTextAreaElement)=>[e.selectionStart,e.selectionEnd])).toEqual([2,4]);
  await page.getByRole('button', { name: '聊天菜单' }).click();
  await page.getByRole('button', { name: '项目工具', exact: true }).click(); await expect.poll(async () => (await calls()).at(-1)?.kind).toBe('layout');
  await button('自适应宽度').click(); await button('读取页面').click(); await expect(panel).toContainText('Packing checklist');
  await page.locator('.gear-anchor > button').click(); await page.locator('[data-menu=settings]').click();
  await expect(page.locator('.settings-dialog')).toBeVisible(); await page.keyboard.press('Escape');
  await expect(page.locator('.settings-dialog')).toHaveCount(0);
  await expect(draft).toHaveValue('保留草稿和选区');
  expect(await draft.evaluate((e:HTMLTextAreaElement)=>[e.selectionStart,e.selectionEnd])).toEqual([2,4]);
  await expect.poll(async () => (await calls()).at(-1)?.kind).toBe('layout');
  await page.locator('[data-area=main]').nth(1).click(); await expect.poll(async () => (await calls()).at(-1)?.kind).toBe('close');
  const records = await calls();
  expect(records.filter(v=>v.kind==='open')).toHaveLength(1);
  expect(records.filter(v=>v.kind==='click')).toHaveLength(1);
  expect(new Set(records.map(v=>v.sessionId)).size).toBe(1);
  expect(records.map(v=>v.kind)).toEqual(expect.arrayContaining(['navigate','back','forward','reload','hide','layout','capture','close']));
  await expect(panel).toHaveCount(0); await expect(page.locator('.inspector')).not.toContainText('Packing checklist'); expect(errors).toEqual([]);
});

test('Preview shell: unavailable project entry and narrow controls keep the original draft', async ({page},info) => {
  await page.emulateMedia({colorScheme:'dark'});
  const {draft,panel,button,calls,errors} = await shell(page);
  await page.setViewportSize({width:320,height:720});
  await page.getByRole('button', { name: '聊天菜单' }).click();
  await page.getByRole('button', { name: '项目工具', exact: true }).click();
  const path=panel.getByRole('textbox');await path.fill('missing.html');await button('打开网页').click();
  await expect(panel.getByRole('alert')).toContainText('页面未验证'); await expect(path).toHaveValue('missing.html');
  await expect.poll(()=>panel.evaluate(el=>el.scrollWidth-el.clientWidth)).toBeLessThanOrEqual(1);
  if (info.project.name==='chromium') await page.screenshot({path:info.outputPath('missing.png')});
  await path.fill('https://example.invalid/');await button('打开网页').click();await expect(panel.getByRole('alert')).toContainText('相对路径');
  await path.fill('目录/'.repeat(28)+'index.html'); await button('打开网页').click(); await expect(button('读取页面')).toBeInViewport();
  await expect.poll(()=>panel.evaluate(el=>el.scrollWidth-el.clientWidth)).toBeLessThanOrEqual(1);
  await button('关闭网页').click(); await expect(panel.locator('.preview-slot')).toHaveCount(0);
  expect((await calls()).filter(v=>v.kind==='open')).toHaveLength(3);
  await page.getByRole('button',{name:'收起右栏'}).click(); await expect(draft).toHaveValue('保留草稿和选区'); expect(errors).toEqual([]);
});

test('Observer: same visible document, mobile handoff, console, stale controls and native browser screenshot', async ({page},info) => {
  await page.addInitScript({content: await readFile('src-tauri/src/workspace/preview/observe.js','utf8')});
  await page.setViewportSize({width:760,height:640}); await page.goto('/tests/fixtures/website/index.html');
  const read=()=>page.evaluate(()=>Reflect.get(window,'__zonePreview')());
  const marker=crypto.randomUUID(); await page.locator('#note').fill(marker);
  await page.evaluate(()=>console.error('preview fixture: navigation'));
  const first=await read(); expect(first.width).toBe(760);expect(first.errors).toContain('preview fixture: navigation');
  expect(first.text).not.toContain(marker);
  // Wait for the fixture's own matchMedia listener to finish closing the desktop disclosure.
  // WebKit may report the new width before delivering the change event.
  await page.evaluate(() => {
    const narrow = matchMedia('(max-width: 640px)');
    narrow.addEventListener('change', () => document.body.dataset.narrowReady = String(narrow.matches), { once: true });
  });
  await page.setViewportSize({width:360,height:640});
  await expect(page.locator('body')).toHaveAttribute('data-narrow-ready', 'true');
  await expect(page.locator('nav')).toBeHidden();
  const mobile=await read(); expect(mobile.page).toBe(first.page);expect(mobile.width).toBe(360);
  const target=mobile.controls.find((c:{name:string})=>c.name==='Menu'); expect(target).toBeTruthy();
  const click=()=>page.evaluate(req=>Reflect.get(window,'__zonePreview')(req),{page:mobile.page,target:target.target});
  expect(await click()).toMatchObject({clicked:true,page:first.page});await expect(page.locator('nav')).toBeVisible();
  expect(await click()).toBeNull(); await expect(page.locator('nav')).toBeVisible();
  if (info.project.name==='chromium') await page.screenshot({path:info.outputPath('observer.png')});
  await page.getByRole('button',{name:'Menu'}).click(); await expect(page.locator('nav')).toBeHidden();
  await page.setViewportSize({width:760,height:640}); await expect(page.locator('nav')).toBeVisible();
  expect((await read()).page).toBe(first.page);await expect(page.locator('#note')).toHaveValue(marker);
  await page.reload();expect((await read()).page).not.toBe(first.page);expect(await click()).toBeNull();
});
