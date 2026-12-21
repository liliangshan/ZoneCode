import { expect, test, type Page } from '@playwright/test';
import type { StoredProject } from '../../src/bridge/storage';
import type { CloseIntent } from '../../src/shell/projects';
import { languages, translator, type Language } from '../../src/i18n/index.ts';

const id = 'b938e5ba-c225-4f62-a3ce-0468ac08c121';
const token = '4f3d0d23-18f0-4789-94fa-20fff0a2a9cb';
type Request = { projectId: string; chatArea?: string; action?: { kind: CloseIntent['kind'] }; token?: string; decision?: string };

/** Simulate only native replies. Keep the real navigation, dialog, settings, chat and focus handling. */
async function desktop(page: Page, mode: 'live' | 'review' | 'narrow' | 'failure' | 'reap-timeout' | 'idle-failure' | 'cancel-recovery' | 'pending-gate' | 'late-cancel' | 'late-stop',
    locale?: {language: Language; theme: 'light' | 'dark'}) {
  let pendingRelease: 'cancel' | 'stop' | undefined;
  const narrow = mode === 'narrow' || !!locale;
  const row: StoredProject = { projectId: id, path: narrow ? `/workspace/${'standort-'.repeat(11)}/website` : '/workspace/app/website',
    displayName: narrow ? 'WebsiteNavigationÜberarbeitung'.repeat(3) : '网站改版', state: 'open',
    closing: mode === 'review' ? { token, kind: 'archive' } : undefined };
  const decisions: Request[] = [], reads: string[] = [], unexpected: string[] = [];
  const runtimes = ['main', 'parallel'].map((chatArea, i) => ({ projectId: id, chatArea, status: 'running', generation: i + 1, pid: 3415 + i, cwd: row.path, failure: null }));
  page.on('pageerror', error => unexpected.push(error.message));
  await page.exposeFunction('closeContract', (cmd: string, args: Request) => {
    if (cmd === 'load_preferences') return { theme: 'dark', language: narrow ? 'de' : 'zh-cn', size: 'normal', uiFont: 'system', chatFont: 'inherit', ...locale };
    if (cmd === 'list_providers') return [];
    if (cmd === 'list_projects') return [{ ...row, runtimes: row.closing ? [] : runtimes, pendingRelease,
      ...(row.closing && (mode==='pending-gate' || pendingRelease==='cancel') ? {pendingConfirmation:{projectId:id,name:row.displayName,intent:row.closing,
        affected:[{area:'main',kind:'question'},{area:'parallel',kind:'permission'}]}} : {}) }];
    if (cmd === 'runtime_states') return row.closing || row.state !== 'open' ? [] : runtimes;
    if (cmd === 'project_action' && args.projectId === id && args.action && !row.closing) {
      row.closing = { kind: args.action.kind, token };
      const affected = mode === 'idle-failure' ? [] : [{ area: 'main', kind: mode === 'failure' ? 'running' : 'question' }, { area: 'parallel', kind: 'permission' }];
      return { confirmation: { projectId: id, name: row.displayName, intent: row.closing, affected },
        ...(mode === 'pending-gate' ? {pendingGate:true,error:'操作尚未完成。记录已保留，请核对任务结果。'} : {}),
        ...(mode === 'idle-failure' ? { error: '磁盘空间不足，本次更改未保存。请释放空间后重试。' } : {}) };
    }
    if (cmd === 'resolve_close' && args.projectId === id && row.closing && args.token === token) {
      decisions.push(args);
      if (mode==='late-cancel' || mode==='late-stop') {
        if (decisions.length===1) {
          pendingRelease=mode==='late-cancel'?'cancel':'stop';
          return {...row,runtimes:[],pendingRelease};
        }
        if (args.decision!==pendingRelease) throw 'STALE';
        pendingRelease=undefined;
      }
      if (args.decision === 'cancel' && mode === 'cancel-recovery') {
        if (decisions.length===1) throw '磁盘空间不足，本次更改未保存。请释放空间后重试。';
        Object.assign(runtimes[1]!,{status:'failed',failure:'preparation',executionReady:false,pid:null});
      }
      if (mode === 'reap-timeout' && args.decision === 'stop' && decisions.length === 1) {
        throw '操作尚未完成。记录已保留，请核对任务结果。';
      }
      if (args.decision === 'stop' && mode === 'failure') throw new Error('private native path');
      if (args.decision !== 'cancel') row.state = args.decision === 'stop' && row.closing.kind === 'archive' ? 'archived' : 'closed';
      row.closing = undefined;
      return { ...row, runtimes: row.state === 'open' ? runtimes : [] };
    }
    if (cmd === 'retry_runtime' && mode==='cancel-recovery' && args.chatArea==='parallel') {
      decisions.push(args);
      Object.assign(runtimes[1]!, {generation:3,pid:3417,status:'idle',failure:null,executionReady:true});
      return runtimes[1];
    }
    if (cmd === 'load_area' && args.projectId === id && args.chatArea && row.state !== 'closed') {
      reads.push(args.chatArea);
      const readonly = row.closing || row.state === 'archived';
      return { ...args, state: readonly ? 'archived' : 'open', messages: [{ id: 'saved', role: 'user', createdAt: 1,
        segments: [{ id: 'body', kind: 'text', text: `原记录 · ${args.chatArea}` }] }],
        ...(readonly ? {} : { draft: { text: '原草稿', attachments: [] }, queue: { queueId: 'original', version: 8, paused: 'manual', items: [] } }) };
    }
    unexpected.push(cmd);
    throw new Error('Unexpected desktop request');
  });
  await page.addInitScript(() => {
    if (window === window.top) Object.assign(window, { isTauri: true, __TAURI_INTERNALS__: { invoke: Reflect.get(window, 'closeContract') } });
  });
  await page.setViewportSize(narrow ? { width: 320, height: 650 } : { width: 1050, height: 710 });
  await page.goto('/');
  if (narrow) await page.locator('.topbar > .icon-button').first().click();
  const site = page.locator('[data-project]');
  await expect(site).toHaveCount(1);
  const dialog = page.locator('.close-dialog');
  return { site, dialog, reads, decisions, unexpected, chat: page.frameLocator('iframe').locator('[data-id=saved]'),
    /** Trigger the existing project menu, never a direct call to React or the IPC fixture. */
    async begin(kind: 'archive' | 'close') {
      await site.locator('.more-project').click();
      await page.locator(`[data-command=${kind}]`).click();
      await expect(dialog).toBeVisible();
    } };
}

test('Z18 unconfirmed first gate keeps both choices and its original token', async ({page},info)=>{
  const {site,dialog,begin,decisions,chat,reads,unexpected}=await desktop(page,'pending-gate');
  await site.locator('[data-area=main]').click();await expect(chat).toHaveText('原记录 · main');
  await begin('archive');await expect(dialog.getByRole('alert')).toHaveCount(1);
  await expect(dialog).not.toContainText('停止已请求');await expect(dialog.locator('.preference-row')).toHaveCount(2);
  const stop=dialog.getByRole('button',{name:'停止任务并继续'});
  await stop.hover();await expect(stop).toBeEnabled();expect(decisions).toHaveLength(0);
  await page.setViewportSize({width:320,height:760});
  await expect(page.locator('.workspace-shell[data-left=false][data-right=false]')).toBeVisible();
  await expect(stop).toBeInViewport({ratio:1});
  expect(await dialog.evaluate(el=>el.scrollWidth-el.clientWidth)).toBeLessThanOrEqual(1);
  await page.screenshot({path:info.outputPath('z18-gate.png')});
  await page.keyboard.press('Escape');await expect(dialog).toHaveCount(0);
  expect(decisions).toEqual([{projectId:id,token,decision:'cancel'}]);
  await expect(chat).toHaveText('原记录 · main');expect(reads).toEqual(['main']);expect(unexpected).toEqual([]);
});

test('Z18 reload while gate is uncertain restores the original confirmation, not a crash review',async({page})=>{
  const {site,dialog,begin,decisions,unexpected}=await desktop(page,'pending-gate');
  await begin('archive');await page.reload();
  await expect(dialog).toHaveCount(0);
  await site.locator('.restore-project').click();
  await expect(dialog.locator('.preference-row')).toHaveCount(2);
  await expect(dialog.getByRole('button',{name:'停止任务并继续'})).toBeEnabled();
  expect(decisions).toHaveLength(0);
  await page.keyboard.press('Escape');await expect(dialog).toHaveCount(0);
  expect(decisions).toEqual([{projectId:id,token,decision:'cancel'}]);
  await expect(site.locator('.more-project')).toBeVisible();expect(unexpected).toEqual([]);
});

for (const decision of ['cancel','stop'] as const) test(`Z18 reload retries only the visible ${decision} release`,async({page},info)=>{
  const {site,dialog,begin,decisions,unexpected}=await desktop(page,`late-${decision}`);
  await begin('archive');
  if(decision==='cancel') await page.keyboard.press('Escape');
  else await dialog.locator('.filled').click();
  await expect(dialog.getByRole('alert')).toHaveCount(1);
  await expect(dialog.getByRole('button',{name:'停止任务并继续'})).toHaveCount(0);
  await page.reload();
  await site.locator('.restore-project').click();
  await expect(dialog.getByRole('alert')).toHaveCount(1);
  const retry=dialog.getByRole('button',{name:decision==='cancel'?'重试取消':'重试',exact:true});
  await expect(retry).toBeEnabled();
  await page.keyboard.press('Escape');await expect(dialog).toHaveCount(0);
  await site.locator('.restore-project').click();
  expect(decisions).toEqual([{projectId:id,token,decision}]);
  await page.setViewportSize({width:320,height:760});
  await expect(page.locator('.workspace-shell[data-left=false][data-right=false]')).toBeVisible();
  await retry.hover();await retry.focus();await expect(retry).toBeInViewport({ratio:1});
  expect(await dialog.evaluate(el=>el.scrollWidth-el.clientWidth)).toBeLessThanOrEqual(1);
  await page.screenshot({path:info.outputPath(`z18-release-${decision}.png`)});
  await retry.press('Enter');await expect(dialog).toHaveCount(0);
  expect(decisions).toEqual(Array(2).fill({projectId:id,token,decision}));
  if (decision==='cancel') {
    await page.getByRole('button',{name:'展开左栏'}).click();
    await expect(site.locator('.more-project')).toBeVisible();
    await expect(site.locator('.restore-project')).toHaveCount(0);
  } else await expect(site).toHaveAttribute('data-archived','true');
  expect(unexpected).toEqual([]);
});

for (const language of Object.keys(languages) as Language[]) test(`Z18 pending cancel: ${language} long project, both palettes`,async({context},info)=>{
  const t=translator(language);
  for(const theme of ['light','dark'] as const) {
    const page=await context.newPage();
    const {dialog,begin,decisions,unexpected}=await desktop(page,'late-cancel',{language,theme});
    await begin('archive');await page.keyboard.press('Escape');
    const retry=dialog.getByRole('button',{name:t('重试取消'),exact:true});
    await expect(dialog.getByRole('alert')).toHaveText(t('上次操作尚未确认。重试只核对保存结果，不会重发任务。'));
    await expect(dialog.getByRole('alert')).toHaveCount(1);
    await retry.hover();await retry.focus();await expect(retry).toBeFocused();
    await expect(retry).toBeInViewport({ratio:1});
    const overflow=await dialog.evaluate(el=>Math.max(...[el,...el.querySelectorAll('strong,p,.settings-actions,button')].map(n=>n.scrollWidth-n.clientWidth)));
    expect(overflow).toBeLessThanOrEqual(1);
    if(language==='de' && theme==='light') await page.screenshot({path:info.outputPath('z18-de-light.png')});
    await retry.press('Space');await expect(dialog).toHaveCount(0);
    expect(decisions).toEqual(Array(2).fill({projectId:id,token,decision:'cancel'}));expect(unexpected).toEqual([]);
    console.log('Z18 cancel',info.project.name,language,theme,'overflow',overflow);
    await page.close();
  }
});

// The browser only exercises the existing project dialog, never the native quit prompt.
for (const language of Object.keys(languages) as Language[]) test(`Z41 project close reference ${language}`, async ({context},info)=>{
  for (const theme of ['light','dark'] as const) {
    const page = await context.newPage();
    const {dialog,begin,site,chat,decisions,unexpected}=await desktop(page,'late-cancel',{language,theme});
    await site.locator('[data-area=main]').click();
    await expect(chat).toHaveText('原记录 · main');
    await page.locator('.topbar > .icon-button').first().click();
    await begin('archive');
    const back=dialog.locator('.settings-actions button').first();
    await expect(back).toBeFocused();
    await dialog.locator('.filled').hover();
    await page.keyboard.press('Escape');
    const retry=dialog.getByRole('button',{name:translator(language)('重试取消'),exact:true});
    await expect(dialog.getByRole('alert')).toHaveCount(1);
    const frame=page.frameLocator('iframe').locator('[data-chat-view]');
    for (const width of [320,760]) {
      await page.setViewportSize({width:width===320?320:1310,height:880});
      await expect.poll(()=>frame.evaluate(el=>el.clientWidth)).toBe(width);
      await retry.hover(); await retry.focus();
      await expect(retry).toBeFocused(); await expect(retry).toBeInViewport({ratio:1});
      const style=await dialog.evaluate(el=>{
        const row=getComputedStyle(el.querySelector('.preference-row')!);
        const button=getComputedStyle(el.querySelector('.filled')!);
        const overflow=Math.max(...[document.documentElement,el,...el.querySelectorAll('strong,p,.preference-row,.settings-actions,button')].map(n=>n.scrollWidth-n.clientWidth));
        return {overflow,row:[row.paddingTop,row.paddingLeft,row.alignItems],button:[button.borderTopWidth,button.minHeight,button.paddingLeft],font:button.fontSize};
      });
      expect(style.overflow).toBeLessThanOrEqual(1);
      expect(style.row).toEqual(['8px','12px','center']);
      expect(style.button).toEqual(['1px','30px','11px']);
      expect(parseFloat(style.font)).toBeGreaterThan(11);
      if ((language==='de' && theme==='light' && width===320) || (language==='zh-cn' && theme==='dark' && width===760)) {
        console.log('Z41 reference',info.project.name,theme,width,style);
        await dialog.screenshot({path:info.outputPath(`project-${width}.png`)});
      }
    }
    await retry.press('Enter');await expect(dialog).toHaveCount(0);
    await expect(chat).toHaveText('原记录 · main');
    expect(decisions.map(d=>d.decision)).toEqual(['cancel','cancel']);
    expect(unexpected).toEqual([]);
    await page.close();
  }
});

test('Z12 cancel retries the original gate then only the affected area', async ({page},info)=>{
  const {site,dialog,begin,decisions,reads,chat,unexpected}=await desktop(page,'cancel-recovery');
  await site.locator('[data-area=main]').click();await expect(chat).toHaveText('原记录 · main');
  await begin('close');await page.keyboard.press('Escape');
  await expect(dialog.getByRole('alert')).toHaveCount(1);
  await dialog.getByRole('button',{name:'返回',exact:true}).click();await expect(dialog).toHaveCount(0);
  const retry=page.getByRole('button',{name:'重试并行任务区'});
  await retry.hover();await retry.focus();await expect(retry).toBeFocused();
  await expect(site.locator('.small-status').first()).toHaveAttribute('title',/PID 3415/);
  if(info.project.name==='chromium')await page.screenshot({path:info.outputPath('cancel-recovery.png')});
  await retry.press('Enter');await expect(retry).toHaveCount(0);
  await expect(site.locator('.small-status').last()).toHaveAttribute('title',/PID 3417/);
  expect(decisions).toEqual([{projectId:id,token,decision:'cancel'},{projectId:id,token,decision:'cancel'},
    {projectId:id,chatArea:'parallel',generation:2}]);
  await expect(chat).toHaveText('原记录 · main');expect(reads).toEqual(['main']);expect(unexpected).toEqual([]);
});

test('both waiting areas appear before stopping; Escape preserves the original chat and PIDs', async ({ page }, info) => {
  const { site, dialog, begin, decisions, reads, chat, unexpected } = await desktop(page, 'live');
  await site.locator('[data-area=parallel]').click();
  await expect(chat).toHaveText('原记录 · parallel');
  await begin('archive');
  await expect(dialog.locator('.preference-row')).toHaveText(['主工作区等待回答', '并行任务区等待授权']);
  await expect(dialog.getByRole('button', { name: '返回', exact: true })).toBeFocused();
  await dialog.locator('.filled').hover();
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('confirm.png') });
  await page.keyboard.press('Escape');
  await expect(dialog).toHaveCount(0);
  await expect(chat).toHaveText('原记录 · parallel');
  await expect(site.locator('.small-status').last()).toHaveAttribute('title', /PID 3416/);
  expect(reads).toEqual(['parallel']);
  expect(decisions).toEqual([{ projectId: id, token, decision: 'cancel' }]);
  await begin('archive');
  await dialog.locator('.filled').click();
  await expect(site).toHaveAttribute('data-archived', 'true');
  await expect(site.locator('.restore-project')).toBeFocused();
  await expect(page.locator('iframe')).toHaveCount(0);
  expect(decisions[1]).toEqual({ projectId: id, token, decision: 'stop' });
  expect(unexpected).toEqual([]);
});

test('stop with no terminal receipt offers one error and explicit review, never cancellation or success', async ({ page }) => {
  const { site, dialog, begin, decisions, unexpected } = await desktop(page, 'failure');
  await begin('close');
  await expect(dialog.locator('.small-status').first()).toHaveText('运行中');
  await dialog.locator('.filled').click();
  await expect(page.getByRole('alert')).toHaveCount(1);
  await expect(dialog).not.toContainText('private native path');
  await expect(dialog).toContainText('仍暂停派发');
  await expect(site.locator('.closed-label')).toHaveCount(0);
  await dialog.getByRole('button', { name: '返回', exact: true }).click();
  await expect(site.locator('.small-status')).toHaveText(['待核对', '待核对']);
  await site.locator('.restore-project').click();
  await dialog.getByText('核对并保持关闭').click();
  await expect(site.locator('.closed-label')).toBeVisible();
  expect(decisions.map(d => d.decision)).toEqual(['stop', 'review']);
  expect(unexpected).toEqual([]);
});

test('R-L5 close timeout waits for explicit retry of the same stop', async ({ page }) => {
  const { site, dialog, begin, decisions, unexpected } = await desktop(page, 'reap-timeout');
  await begin('close');
  await dialog.getByRole('button', { name: '停止任务并继续' }).click();
  await expect(dialog.getByRole('alert')).toHaveCount(1);
  await expect(dialog).toContainText('仍暂停派发');
  await expect(site.locator('.closed-label')).toHaveCount(0);
  const retry = dialog.getByRole('button', { name: '重试', exact: true });
  await page.setViewportSize({ width: 320, height: 760 });
  await retry.hover();
  await retry.focus();
  await expect(retry).toBeFocused();
  await expect(retry).toBeInViewport({ ratio: 1 });
  expect(await dialog.evaluate(el => el.scrollWidth - el.clientWidth)).toBeLessThanOrEqual(1);
  const original = { projectId: id, token, decision: 'stop' };
  expect(decisions).toEqual([original]);
  await retry.press('Enter');
  await expect(dialog).toHaveCount(0);
  await page.getByRole('button', { name: '展开左栏' }).click();
  await expect(site.locator('.closed-label')).toBeVisible();
  expect(decisions).toEqual([original, original]);
  expect(unexpected).toEqual([]);
});

test('a failed final write on idle close retains a retry with the original token', async ({ page }) => {
  const { site, dialog, begin, decisions, unexpected } = await desktop(page, 'idle-failure');
  await begin('archive');
  await expect(dialog.getByRole('alert')).toContainText('磁盘空间不足');
  await expect(dialog.locator('.preference-row')).toHaveCount(0);
  await dialog.getByRole('button', { name: '重试', exact: true }).click();
  await expect(site).toHaveAttribute('data-archived', 'true');
  expect(decisions).toEqual([{ projectId: id, token, decision: 'stop' }]);
  expect(unexpected).toEqual([]);
});

test('crash review opens both histories read-only with no automatic decision', async ({ page }, info) => {
  const { site, dialog, decisions, chat, reads, unexpected } = await desktop(page, 'review');
  await expect(site.locator('.more-project,.retry')).toHaveCount(0);
  for (const area of ['main', 'parallel']) {
    await site.locator(`[data-area=${area}]`).click();
    await expect(chat).toHaveText(`原记录 · ${area}`);
    await expect(page.locator('.layout-notice')).toContainText('核对关闭操作');
  }
  await site.getByText('核对关闭操作').click();
  await expect(dialog).toContainText('未确认的任务不会重发');
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('review.png') });
  await dialog.getByRole('button', { name: '返回', exact: true }).click();
  expect(decisions).toHaveLength(0);
  await site.getByText('核对关闭操作').click();
  await dialog.locator('.filled').click();
  await expect(site.locator('.closed-label')).toBeVisible();
  expect(reads).toEqual(['main', 'parallel']);
  expect(decisions).toEqual([{ projectId: id, token, decision: 'review' }]);
  expect(unexpected).toEqual([]);
});

test('narrow long labels wrap; Escape keeps the drawer and the native settings describe background mode', async ({ page }, info) => {
  const { begin, dialog, unexpected } = await desktop(page, 'narrow');
  await begin('close');
  expect(await dialog.evaluate(el => el.scrollWidth - el.clientWidth)).toBeLessThanOrEqual(1);
  await expect(dialog.locator('.filled')).toBeInViewport({ ratio: 1 });
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('narrow.png') });
  await page.keyboard.press('Escape');
  await expect(dialog).toHaveCount(0);
  await expect(page.locator('.sidebar')).toBeVisible();
  await page.locator('.sidebar-foot button').last().click();
  await page.locator('[data-menu=settings]').click();
  const note = page.locator('.settings-note').filter({ hasText: 'Hauptfenster anzeigen' });
  await note.scrollIntoViewIfNeeded();
  await expect(note).toContainText('ZoneCode beenden');
  expect(await note.evaluate(el => el.scrollWidth - el.clientWidth)).toBeLessThanOrEqual(1);
  expect(unexpected).toEqual([]);
});
