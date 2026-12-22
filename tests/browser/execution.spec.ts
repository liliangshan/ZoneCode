import { test, expect } from '@playwright/test';
import { riverPng } from './riverPng';
import { desktop } from './executionDesktop';

test('request trace: scoped footers follow cards and late usage never moves the answer', async ({page}, info) => {
  const {chat, submit, push, calls, stop, errors} = await desktop(page);
  await submit();
  const executionId = await page.evaluate(() => Reflect.get(window,'probe').owner.executionId);
  const receipt = (n:number, usage?:object, rev = 1, owner = executionId) => push({type:'request',modelRequestId:`m${n}`,request:{executionId:owner,modelRequestId:`m${n}`,ordinal:n-1,origin:'main',state:usage?'completed':'open',usageRevision:usage?rev:0,usage}});
  const reply = chat.locator('[data-id^="cli-reply-"]');
  const foot = reply.locator('.assistantUsageFooter_07S1Yg');
  for (const n of [1,2,3]) {
    await receipt(n);
    await push({type:'text',segment:n*3,modelRequestId:`m${n}`,delta:n===3?'最终说明':'检查文件'});
    if (n===3) break;
    for (let i=1;i<=n;i++) await push({type:'tool',segment:n*3+i,id:`c${n+i-1}`,modelRequestId:`m${n}`,name:i===n?'Read':'Bash',input:{file_path:'sample.ts'}});
    for (let i=n;i>=1;i--) await push({type:'toolResult',segment:n*3+i,id:`c${n+i-1}`,modelRequestId:`m${n}`,failed:false,content:'样例文件内容'});
    if (n===1) await receipt(1,{input:3000,output:22,cached:22000,cacheWrite:1000});
  }
  await push({type:'text',segment:10,modelRequestId:'m3',delta:'```js\nlet n = 42;\n```'});
  await push({type:'text',segment:11,modelRequestId:'m3',delta:'解释文字'});
  await receipt(3,{input:1,output:0,cached:0,cacheWrite:null});
  await expect(foot).toHaveCount(2);
  await reply.locator('.toolSummary_ZUQaOA').first().click();
  await expect(reply).toContainText('样例文件内容');
  await receipt(2,{input:2000000,output:112233,cached:0,cacheWrite:0},2);
  await receipt(2,{input:999,output:999,cached:999,cacheWrite:999});
  await receipt(2,{input:999,output:999,cached:999,cacheWrite:999},3,'old');
  await push({type:'usage',input:999,output:999,cached:999,cacheWrite:999});
  await expect(stop).toBeEnabled();
  await expect(reply.locator('.toolSummary_ZUQaOA').first()).toHaveAttribute('aria-expanded','true');
  await push({type:'finalParts',segments:[9,10,11]});
  await push({type:'terminal',outcome:'succeeded'});
  await expect(stop).toHaveCount(0);
  await expect(foot).toHaveCount(3);
  await expect(foot.nth(0)).toContainText('84.62%');
  await expect(foot.nth(1)).toContainText('0%');
  await expect(foot.nth(2)).toContainText('—');
  await expect(reply).not.toContainText('999');
  await expect(reply.locator('.requestUsageHeader')).toHaveCount(0);
  await expect(reply.locator('[data-final-part=true]')).toHaveCount(3);
  expect(await reply.locator('[data-segment-id]').evaluateAll(nodes=>nodes.map(el=>el.getAttribute('data-segment-id')).filter(s=>s?.startsWith('cli-')))).toEqual(['cli-3','cli-4','cli-usage-m1','cli-6','cli-7','cli-8','cli-usage-m2','cli-9','cli-10','cli-11','cli-usage-m3']);
  if (info.project.name==='chromium') await page.screenshot({path:info.outputPath('scoped.png')});
  await page.setViewportSize({width:320,height:710}); await page.emulateMedia({colorScheme:'light'});
  await foot.nth(1).hover();
  expect(await foot.evaluateAll(nodes=>nodes.every(el=>el.scrollWidth<=el.clientWidth+1))).toBe(true);
  if (info.project.name==='chromium') await page.screenshot({path:info.outputPath('scoped-narrow.png')});
  const scoped = await foot.allTextContents();
  // Switch via the desktop sidebar after measuring the narrow chat, where it is a drawer.
  await page.setViewportSize({width:1120,height:740});
  await page.locator('[data-area=parallel]').click();
  await expect(chat.locator('[data-role=messages]')).toContainText('暂无历史记录');
  await page.locator('[data-area=main]').click();
  await expect(foot).toHaveText(scoped);
  await expect(reply.locator('[data-final-part=true]')).toHaveCount(3);
  await expect(reply.getByText('检查文件',{exact:true})).toHaveCount(2);
  expect((await calls()).map(c=>c.command)).toEqual(['submit_execution','watch_execution']);
  expect(errors).toEqual([]);
});

for (const structured of [false, true]) test(`Image result is one native user bubble before the streamed reply and after navigation (${structured?'task process':'legacy'})`, async ({page},info) => {
  const {chat,input,calls,push,action,errors} = await desktop(page);
  await page.evaluate(enabled=>{Reflect.get(window,'probe').structured=enabled;},structured);
  await input.fill('保留这段草稿');
  await page.evaluate(url => { Reflect.get(window,'probe').picture = url; }, await riverPng(page));
  await action('deliverImage');
  const messages = chat.locator('[data-role=messages]');
  const users = messages.locator('[data-role=user]');
  await expect(users).toHaveCount(1);
  await expect(users).toHaveAttribute('data-id', /^image-result-/);
  await expect(users.locator('.user-message-copy')).toHaveCount(0);
  const id = await users.getAttribute('data-id');
  await expect(users.locator('.chat-image-preview img')).toBeVisible();
  await expect.poll(async () => (await calls()).filter(c => c.command === 'watch_execution').length).toBe(1);
  await push({ type:'text',segment:0,delta:'已收到图片结果。' });
  await expect(messages).toContainText('已收到图片结果。');
  await expect(messages).not.toContainText('image summary');
  await expect(users).toHaveCount(1);
  await push({type:'usage',input:8,output:4,cached:0,cacheWrite:null});
  if (structured) {
    await push({type:'finalParts',segments:[0]});
    await push({type:'taskState',phase:'succeeded',elapsedMs:1000});
  }
  await push({type:'terminal',outcome:'succeeded'});
  await expect(chat.locator('[data-queue-action=stop]')).toHaveCount(0);
  await page.locator('[data-area=parallel]').click();
  await expect(users).toHaveCount(0);
  await page.locator('[data-area=main]').click();
  await expect(users).toHaveAttribute('data-id', id!);
  await expect(users.locator('.chat-image-preview img')).toBeVisible();
  await expect(messages).toContainText('已收到图片结果。');
  await expect(input).toHaveValue('保留这段草稿');
  await users.locator('.chat-image-preview img').hover();
  await page.screenshot({path:info.outputPath('delivered.png')});
  expect((await calls()).map(c=>c.command)).toEqual(['watch_execution']);
  expect(errors).toEqual([]);
});

test('Read images stay under the collapsed tool, zoom locally and never enter text or a foreign chat', async ({ page }, info) => {
  const { errors, chat, input, submit, calls, push } = await desktop(page);
  const url = await riverPng(page);
  const image = { type: 'image', source: { type: 'base64', media_type: 'image/png', data: url.split(',')[1] } };
  const path = '/work/site/.LLSOAI/openapi-image-generation/images/cadb836a-1efe-4d0f-892b-ceb93841744d.png';
  await submit(); await input.fill('保留草稿');
  const reply = chat.locator('[data-id^="cli-reply-"]');
  const card = reply.locator('[data-tool-name="Read"]').first();
  await push({ type: 'tool', segment: 0, id: 'read-image', name: 'Read', input: { file_path: path } });
  await push({ type:'toolResult', segment:0, id:'foreign', failed:false, content:[image] }, true);
  await expect(card.locator('img')).toHaveCount(0);
  await push({ type:'toolResult', segment:0, id:'read-image', failed:false, content:[image, {type:'text',text:'PNG · 900 × 600'}] });
  const thumbnail = card.locator('.chat-image-preview img');
  await expect(thumbnail).toBeVisible();
  await expect(card.locator('.toolSummary_ZUQaOA')).toHaveAttribute('aria-expanded','false');
  await expect(thumbnail).toHaveAttribute('alt', 'cadb836a-1efe-4d0f-892b-ceb93841744d.png');
  await card.locator('.toolSummary_ZUQaOA').click();
  await expect(card).toContainText('PNG · 900 × 600');
  await expect(card).not.toContainText(/base64|iVBOR/);
  expect(await card.getAttribute('data-segment-sig')).not.toContain('iVBOR');
  await card.locator('.toolSummary_ZUQaOA').click();
  await push({type:'text',segment:1,delta:'图片读取成功。'});
  await push({type:'usage',input:12,output:4,cached:0,cacheWrite:null});
  await push({type:'terminal',outcome:'succeeded'});
  await expect(reply).toContainText('图片读取成功。'); await expect(thumbnail).toHaveCount(1);
  await thumbnail.hover(); await page.screenshot({path:info.outputPath('read.png')});
  await thumbnail.click(); await expect(page.locator('dialog.image-preview img')).toHaveAttribute('src',url);
  await page.screenshot({path:info.outputPath('read-large.png')});
  await page.keyboard.press('Escape'); await expect(input).toHaveValue('保留草稿');
  await page.setViewportSize({ width:320, height:720 }); await page.emulateMedia({ colorScheme:'light' });
  await thumbnail.scrollIntoViewIfNeeded(); await expect(thumbnail).toBeInViewport({ratio:1});
  for (const node of [card,reply,chat.locator('[data-role=messages]')]) expect(await node.evaluate(el=>el.scrollWidth-el.clientWidth)).toBeLessThanOrEqual(1);
  await page.screenshot({path:info.outputPath('read-narrow.png')});
  expect((await calls()).map(c=>c.command)).toEqual(['submit_execution','watch_execution']);
  await page.setViewportSize({ width:1120, height:740 });
  await page.locator('[data-area=parallel]').click(); await expect(chat.locator('[data-role=messages]')).toContainText('暂无历史记录');
  await expect(chat.locator('.chat-image-preview')).toHaveCount(0); expect(errors).toEqual([]);
});

test('Read rejects failed, corrupt, remote and active image blocks without fetching a path', async ({ page }) => {
  const { errors, chat, submit, calls, push } = await desktop(page);
  const requests: string[] = [];
  page.on('request', req => { if (/outside.invalid/.test(req.url())) requests.push(req.url()); });
  const data=(await riverPng(page)).split(',')[1];
  await submit();
  for(const [segment, source] of [
    { type:'base64',media_type:'image/png',data },
    { type:'base64',media_type:'image/svg+xml',data },
    { type:'url',url:'https://outside.invalid/test.png' },
    { type:'base64',media_type:'image/png',data:'YWJj' },
  ].entries()) {
    const id = `read-${segment}`;
    await push({type:'tool',segment,id,name:'Read',input:{file_path:'not-enough.png'}});
    await push({type:'toolResult',segment,id,failed:segment===0,content:[{type:'image',source}]});
  }
  await push({type:'terminal',outcome:'succeeded'});
  const cards=chat.locator('[data-tool-name="Read"]'); await expect(cards).toHaveCount(4);
  await expect(cards.locator('.chat-read-images button')).toHaveCount(0);
  await expect(cards.locator('img')).toHaveCount(0); expect(requests).toEqual([]);
  expect((await calls()).map(c=>c.command)).toEqual(['submit_execution','watch_execution']);expect(errors).toEqual([]);
});

test('native stream: stable text, visible thinking, tools, compaction, usage and terminal order', async ({ page }, info) => {
  const { errors, chat, input, stop, submit, calls, push } = await desktop(page);
  await submit(); await expect(input).toHaveValue('');
  const reply = chat.locator('[data-id^="cli-reply-"]');
  await push({ type: 'thinking', segment: 0, delta: '样例步骤' });
  await push({ type: 'text', segment: 1, delta: '第一段' });
  await expect(reply).toContainText('第一段');
  await push({ type: 'text', segment: 1, delta: '串区' }, true);
  await push({ type: 'tool', segment: 2, id: 'read-1', name: 'Read', input: { file_path: 'sample.ts' } });
  await push({ type: 'toolResult', segment: 2, id: 'read-1', failed: false, content: '样例文件内容' });
  await expect(reply.locator('[data-tool-status=success]')).toBeVisible();
  await reply.locator('.toolSummary_ZUQaOA').click();
  await expect(reply).toContainText('样例文件内容'); await expect(stop).toBeEnabled();
  await stop.hover();
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('stream.png') });
  await push({ type: 'compacting' }); await expect(input).toBeDisabled();
  await push({ type: 'compacted', before: 900, after: 300 }); await expect(input).toBeEnabled();
  await push({ type: 'usage', input: 13, output: 7, cached: 2, cacheWrite: null });
  await push({ type: 'text', segment: 3, delta: '第二段' });
  await push({ type: 'terminal', outcome: 'succeeded' });
  await expect(stop).toHaveCount(0); await expect(reply).toContainText('第二段');
  await expect(reply).not.toContainText('串区');
  await expect(reply.locator('.assistantUsageFooter_07S1Yg')).toContainText('13');
  await expect(reply.locator('.assistantUsageFooter_07S1Yg')).toContainText('7');
  const footer = reply.locator('.assistantUsageFooter_07S1Yg');
  const liveUsage = await footer.innerText();
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('usage-live.png') });
  for (let i = 0; i < 2; i++) {
    await page.locator('[data-area=parallel]').click();
    await expect(chat.locator('[data-role=messages]')).toContainText('暂无历史记录');
    await expect(chat.locator('.assistantUsageFooter_07S1Yg')).toHaveCount(0);
    await page.locator('[data-area=main]').click();
    await expect(reply).toContainText('第一段第二段');
    await expect(footer).toHaveCount(1);
    await expect(footer).toHaveText(liveUsage);
  }
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('usage-restored.png') });
  expect((await calls()).map(c => c.command)).toEqual(['submit_execution', 'watch_execution']);
  expect(errors).toEqual([]);
});

test('native stream: usage from a background turn belongs to the original reply', async ({ page }, info) => {
  const { errors, chat, submit, calls, push } = await desktop(page);
  await submit();
  await push({ type: 'usage', input: 13, output: 0, cached: 0, cacheWrite: 0 });
  await page.locator('[data-area=parallel]').click();
  await expect(chat.locator('[data-role=messages]')).toContainText('暂无历史记录');
  await push({ type: 'usage', input: 1000000, output: 2468, cached: 3000000, cacheWrite: 0 });
  await push({ type: 'terminal', outcome: 'succeeded' });
  await expect(chat.locator('.assistantUsageFooter_07S1Yg')).toHaveCount(0);
  await page.locator('[data-area=main]').click();
  const reply = chat.locator('[data-id^="cli-reply-"]');
  await expect(reply).toContainText('任务已完成');
  const footer = reply.locator('.assistantUsageFooter_07S1Yg');
  await expect(footer).toHaveCount(1); await expect(footer).toContainText('75%');
  await expect(footer).toContainText(/缓存写\s*0/);
  await page.setViewportSize({ width: 320, height: 710 }); await page.emulateMedia({ colorScheme: 'light' });
  await footer.hover(); await expect(footer).toBeInViewport();
  expect(await footer.evaluate(el => el.scrollWidth - el.clientWidth)).toBeLessThanOrEqual(1);
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('usage-background.png') });
  expect((await calls()).map(c => c.command)).toEqual(['submit_execution', 'watch_execution']);
  expect(errors).toEqual([]);
});

test('native stream: question and permission retain IDs, denial and retry keep the original modal', async ({ page }, info) => {
  const { errors, chat, submit, calls, push, action, stop } = await desktop(page);
  await submit();
  await push({ type: 'question', requestId: 'q1', questions: [{ question: '选择主题', options: [{ label: '浅色' }, { label: '深色' }] }] });
  const dialog = chat.locator('.ask-modal');
  const confirm = dialog.locator('.ask-modal__btn--primary');
  await dialog.locator('[data-label="深色"]').click(); await confirm.hover();
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('question.png') });
  await action('reject'); await confirm.click();
  await expect(dialog.getByRole('alert')).toHaveCount(1); await expect(confirm).toBeEnabled();
  await confirm.click(); await expect(dialog).toHaveCount(0);
  await page.setViewportSize({ width: 320, height: 670 });
  await page.emulateMedia({ colorScheme: 'light' });
  await push({ type: 'permission', requestId: 'a1', name: 'Read', input: { path: 'very-long-path-'.repeat(9) + '.ts' } });
  await expect(dialog.locator('textarea, .ask-modal__subtitle')).toHaveCount(0); await expect(confirm).toBeDisabled();
  await dialog.locator('[data-label="拒绝"]').click();
  await expect(confirm).toBeEnabled();
  await confirm.hover();
  await expect(dialog.locator('.ask-modal__btn--ghost')).toBeInViewport();
  expect(await dialog.locator('.ask-modal__body').evaluate(el => el.scrollWidth - el.clientWidth)).toBeLessThanOrEqual(1);
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('permission.png') });
  await confirm.click(); await expect(dialog).toHaveCount(0); await expect(stop).toBeVisible();
  const answers = (await calls()).filter(c => c.command === 'answer_execution');
  expect(answers.map(c => c.args.requestId)).toEqual(['q1', 'q1', 'a1']);
  expect(answers[1]?.args.decision).toEqual({ action: 'respond', replies: [{ index: 0, choices: [1], custom: '' }] });
  expect(answers[2]?.args.decision).toEqual({ action: 'deny' });
  await push({ type: 'terminal', outcome: 'failed' });
  await expect(chat.locator('[data-id^="cli-reply-"]')).toContainText('任务失败');
  expect(errors).toEqual([]);
});

test('relay rejects an unavailable tool once, preserving the original reply on navigation', async ({page},info) => {
  const {chat,submit,push,calls,errors} = await desktop(page);
  await submit();
  const history = chat.locator('[data-role=messages]');
  const text = '模型请求了本轮不可用的工具，已阻止调用。';
  await push({type:'text',segment:0,delta:'正在准备文档。'});
  await push({type:'relayIssue',code:'ZC_TOOL_UNAVAILABLE'});
  await push({type:'terminal',outcome:'failed'});
  await expect(history.getByText(text,{exact:true})).toHaveCount(1);
  await expect(history).not.toContainText(/API Error|ZC_|任务失败|结果不明|未缓存输入/);
  await history.getByText(text).hover();
  await page.screenshot({path:info.outputPath('relay-failed.png')});
  await page.locator('[data-area=parallel]').click();
  await expect(history).not.toContainText(text);
  await page.locator('[data-area=main]').click();
  await expect(history.getByText(text,{exact:true})).toHaveCount(1);
  await expect(history).toContainText('正在准备文档。');
  await page.setViewportSize({width:320,height:720});
  await page.emulateMedia({colorScheme:'light'});
  expect(await history.evaluate(el=>el.scrollWidth-el.clientWidth)).toBeLessThanOrEqual(1);
  await page.screenshot({path:info.outputPath('relay-restored.png')});
  expect((await calls()).filter(c=>c.command==='submit_execution')).toHaveLength(1);
  expect(errors).toEqual([]);
});

test('native stream: stop stays pending until the original terminal, unknown never retries', async ({ page }, info) => {
  const { errors, chat, stop, send, submit, calls, push } = await desktop(page);
  await submit(); await push({ type: 'text', segment: 0, delta: '部分输出' });
  await stop.click(); await stop.click(); await expect(stop).toBeVisible();
  await expect(chat.locator('[data-role=chat-toast]')).toHaveText('正在核对停止结果…');
  const requests = await calls();
  const stops = requests.filter(c => c.command === 'stop_execution');
  expect(stops).toHaveLength(1); expect(stops[0]?.args.execution).toEqual(requests[1]?.args.execution);
  await push({ type: 'terminal', outcome: 'unknown' });
  await expect(stop).toHaveCount(0); await expect(send).toBeHidden();
  await expect(chat.locator('[data-state=unknown]')).toBeVisible();
  await expect(chat.locator('[data-id^="cli-reply-"]')).toContainText('结果不明，请核对。未自动重发。');
  await expect(chat.locator('body')).not.toContainText('任务已取消');
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('unknown.png') });
  expect((await calls()).filter(c => c.command === 'submit_execution')).toHaveLength(1); expect(errors).toEqual([]);
});

test('native stream: navigation detaches the old view, late receipts never erase a later draft', async ({ page }) => {
  const { errors, chat, input, send, stop, calls, push, action } = await desktop(page);
  await action('delay'); await input.fill('测试任务'); await send.click(); await input.fill('下一条草稿');
  await action('release'); await expect(stop).toBeVisible(); await expect(input).toHaveValue('下一条草稿');
  await page.locator('[data-area=parallel]').click(); await expect(chat.locator('[data-role=composer]')).toHaveValue('');
  await push({ type: 'text', segment: 0, delta: '只在主区显示' }); await expect(chat.locator('body')).not.toContainText('只在主区显示');
  await page.locator('[data-area=main]').click(); await expect(chat.locator('body')).toContainText('只在主区显示');
  await expect(stop).toBeVisible(); await stop.click(); await push({ type: 'terminal', outcome: 'cancelled' });
  await expect(chat.locator('body')).toContainText('任务已取消');
  expect((await calls()).filter(c => c.command === 'submit_execution')).toHaveLength(1); expect(errors).toEqual([]);
});

test('controls: indexed mixed replies, duplicate submission, navigation, cancellation and original stop', async ({ page }, info) => {
  const { chat, errors, submit, calls, push, action, stop } = await desktop(page);
  await submit();
  const dialog = chat.locator('.ask-modal');
  const button = dialog.locator('.ask-modal__btn--primary');
  const cancel = dialog.locator('.ask-modal__btn--cancel');
  const panel = (index: number) => dialog.locator(`[data-q-index="${index}"]`);
  const question = { type: 'question', requestId: 'batch', questions: [
    { header: '主题', question: '选择主题', options: [{ label: '浅色' }, { label: '深色' }] },
    { header: '页面', question: '更新哪些页面？', multiSelect: true, options: [{ label: '首页, 导航' }, { label: '帮助' }] },
    { header: '备注', question: '还有哪些调整？', options: [] },
  ] };
  await push(question); await push(question);
  await expect(page.locator('[data-area=main]')).toContainText('待回答');
  await expect(dialog).toHaveCount(1);
  await panel(0).getByText('浅色').click(); await panel(0).getByText('深色').click();
  await expect(panel(0).locator('.is-selected')).toHaveCount(1);
  await panel(1).getByText('首页, 导航').click(); await panel(1).getByText('帮助').click();
  await expect(panel(1).locator('.is-selected')).toHaveCount(2);
  await panel(1).locator('textarea').fill('仅移动版');
  await expect(button).toBeDisabled();
  await panel(2).locator('textarea').fill('保留桌面布局');
  await button.hover(); await expect(button).toBeEnabled();
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('mixed.png') });
  await action('delay'); await button.click(); await expect(button).toBeDisabled(); await expect(cancel).toBeDisabled();
  await button.evaluate((el: HTMLButtonElement) => el.click());
  await action('release'); await expect(dialog).toHaveCount(0); await expect(stop).toBeVisible();
  const answers = (await calls()).filter(c => c.command === 'answer_execution');
  expect(answers).toHaveLength(1);
  expect(answers[0]!.args.decision).toEqual({ action: 'respond', replies: [
    { index: 0, choices: [1], custom: '' }, { index: 1, choices: [0,1], custom: '仅移动版' }, { index: 2, choices: [], custom: '保留桌面布局' },
  ] });
  await push({ type: 'permission', requestId: 'edit', name: 'Edit', input: { file_path: 'index.html', old_string: 'Home', new_string: '首页' } });
  await expect(page.locator('[data-area=main]')).toContainText('等待授权');
  await page.locator('[data-area=parallel]').click(); await expect(chat.locator('[data-role=messages]')).toContainText('暂无历史记录');
  await expect(dialog).toHaveCount(0); await page.locator('[data-area=main]').click();
  await expect(dialog).toContainText('index.html'); await expect(button).toBeDisabled();
  await dialog.getByText('允许', { exact: true }).click(); await button.hover();
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('allow.png') });
  await button.click(); await action('release'); await expect(dialog).toHaveCount(0);
  await page.setViewportSize({ width: 320, height: 700 }); await page.emulateMedia({ colorScheme: 'light' });
  await push({ type: 'question', requestId: 'cancel-one', questions: [{ question: '更新说明', options: [{ label: '保留' + 'very-long-label-'.repeat(8) }] }] });
  await expect(cancel).toBeInViewport({ ratio: 1 }); await cancel.hover();
  expect(await dialog.locator('.ask-modal__body').evaluate(el => el.scrollWidth - el.clientWidth)).toBeLessThanOrEqual(1);
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('cancel.png') });
  await cancel.click(); await action('release'); await expect(dialog).toHaveCount(0);
  await expect(stop).toBeVisible(); await push({ type: 'text', segment: 0, delta: '继续原任务' });
  await expect(chat.locator('[data-id^="cli-reply-"]')).toHaveText('继续原任务');
  await push({ type: 'permission', requestId: 'stop-here', name: 'Read', input: { file_path: 'test.html' } });
  await dialog.locator('.ask-modal__btn--ghost').click(); await push({ type: 'terminal', outcome: 'cancelled' });
  await expect(dialog).toHaveCount(0); await expect(stop).toHaveCount(0);
  const rows = await calls();
  expect(rows.filter(c => c.command === 'submit_execution')).toHaveLength(1);
  const replies = rows.filter(c => c.command === 'answer_execution');
  expect(replies.map(c => c.args.decision.action)).toEqual(['respond', 'allow', 'cancel']);
  expect(replies.every(c => c.args.execution.executionId === replies[0]!.args.execution.executionId)).toBe(true);
  expect(rows.filter(c => c.command === 'stop_execution').map(c => c.args)).toEqual([{ execution: replies[0]!.args.execution, requestId: 'stop-here' }]);
  expect(errors).toEqual([]);
});

test('native stream: foreign submission receipt never clears text or subscribes', async ({ page }) => {
  const { chat, input, send, calls, action } = await desktop(page);
  await action('invalid'); await input.fill('保留输入'); await send.click();
  await expect(chat.locator('[data-role=chat-toast]')).toContainText('结果不明');
  await expect(input).toHaveValue('保留输入');
  await expect(chat.locator('[data-queue-action=reconnect]')).toBeVisible();
  const operations = await calls();
  expect(operations.map(c => c.command)).toEqual(['submit_execution','lookup_submission']);
  expect(operations[1]!.args.submissionId).toBe(operations[0]!.args.input.submissionId);
  await expect(chat.locator('[data-cli-input]')).toHaveCount(0);
  await expect(send).toBeDisabled();
});
