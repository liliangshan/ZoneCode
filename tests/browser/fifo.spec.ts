import { test, expect } from '@playwright/test';
import { desktopQueue } from './desktopQueue';

test('FIFO activity: local time, no table refresh, stale scopes, midnight and handoff', async ({page}, info) => {
  const {queue, action, send, calls, errors, finish} = await desktopQueue(page);
  const counters = () => page.evaluate(() => Reflect.get(window,'fifo').counters());
  await send('A：整理测试结果和很长的任务标题，确保窄屏显示时省略多余内容而不是挤掉最近响应时间。');
  await send('B：调整布局');
  await action('begin').click();
  const editor = queue.locator('textarea');
  await editor.fill('保留选区和输入草稿');
  const stamp = queue.locator('li time');
  await expect(stamp).toHaveCount(0);
  await editor.evaluate((el:HTMLTextAreaElement) => {
    el.setSelectionRange(2,6,'backward');
    const list = el.closest('ol')!;
    const stats = {list, editor:el, scroll:list.scrollTop, replaced:0, timeWrites:0};
    Reflect.set(window,'observeTiming',stats);
    new MutationObserver(changes => {
      for (const change of changes) {
        if (change.target === list || change.target === list.parentElement) stats.replaced++;
        if ((change.target as Element).nodeName === 'TIME' || [...change.addedNodes].some(n=>n.nodeName==='TIME')) stats.timeWrites++;
      }
    }).observe(list.parentElement!,{childList:true,subtree:true});
  });
  const before = await counters();
  await page.evaluate(() => {
    const {tick}=Reflect.get(window,'fifo');
    const at = new Date(2026,11,16,9,8,7,50).getTime();
    for (let n=0;n<=100;n++) tick(at+n,n+1,7050+n);
  });
  await expect(stamp).toHaveText('09:08:07');
  await expect(stamp).toHaveAttribute('datetime','09:08:07');
  expect(await stamp.evaluate(el => [el.parentElement?.querySelector('.task-queue__badge')?.textContent,el.previousElementSibling?.className])).toEqual(['执行中','task-queue__text']);
  await expect.poll(async () => (await counters()).polls).toBeGreaterThan(before.polls);
  await expect(stamp).toHaveText('09:08:07');
  expect(await editor.evaluate(()=>Reflect.get(window,'observeTiming').timeWrites)).toBe(1);
  await page.evaluate(()=>{
    const {tick}=Reflect.get(window,'fifo');
    const at=new Date(2026,11,16,9,8,38).getTime();
    tick(at,102,38000,{},true);
  });
  await expect(stamp).toHaveText('09:08:38');
  await page.evaluate(()=>{
    const {tick}=Reflect.get(window,'fifo');
    const at=new Date(2026,11,16,9,8,39).getTime();
    for (const extra of [{generation:8},{executionId:'old'},{queueId:'other'},{itemId:'old'},{chatArea:'parallel'},{projectId:'other'}]) tick(at,1000,39000,extra);
    tick(at,100,39000);
  });
  await expect(stamp).toHaveText('09:08:38');
  expect(await editor.evaluate((el:HTMLTextAreaElement)=>{
    const t=Reflect.get(window,'observeTiming');
    return [t.list===el.closest('ol'),t.editor===el,document.activeElement===el,el.selectionStart,el.selectionEnd,el.selectionDirection,t.scroll===t.list.scrollTop,t.replaced,t.timeWrites];
  })).toEqual([true,true,true,2,6,'backward',true,0,2]);
  await expect(editor).toHaveValue('保留选区和输入草稿');
  expect(await counters()).toMatchObject({loads:before.loads,version:before.version});
  if(info.project.name==='chromium') await page.screenshot({path:info.outputPath('activity-edit.png')});
  await action('save').click(); await expect(editor).toHaveCount(0);
  await action('toggle').click(); await expect(queue.locator('ol')).toBeHidden();
  await page.evaluate(()=>Reflect.get(window,'fifo').tick(new Date(2026,11,16,23,59,59).getTime(),103,41000));
  await action('toggle').click(); await expect(stamp).toHaveText('23:59:59');
  await page.evaluate(()=>Reflect.get(window,'fifo').tick(new Date(2026,11,17,0,0,0).getTime(),104,42000));
  await expect(stamp).toHaveText('00:00:00');
  await page.setViewportSize({width:320,height:760});await page.emulateMedia({colorScheme:'light'});
  await stamp.hover(); await expect(stamp).toBeInViewport();
  expect(await queue.evaluate(el=>el.scrollWidth-el.clientWidth)).toBeLessThanOrEqual(1);
  if(info.project.name==='chromium') await page.screenshot({path:info.outputPath('activity-midnight.png')});
  await page.setViewportSize({width:1120,height:780});
  await page.locator('[data-area=parallel]').click(); await expect(queue).toBeHidden();
  await page.locator('[data-area=main]').click(); await expect(stamp).toHaveText('00:00:00');
  const old=await page.evaluate(()=>Reflect.get(window,'fifo').current());
  await finish('succeeded');
  await expect(queue.locator('li[data-state=running]')).toContainText('保留选区和输入草稿');
  await expect(stamp).toHaveCount(0);
  await page.evaluate(old=>Reflect.get(window,'fifo').tick(Date.now(),500,500,old),old);
  await expect(stamp).toHaveCount(0);
  await page.evaluate(()=>Reflect.get(window,'fifo').tick(new Date(2026,11,17,0,0,3).getTime(),1,1800));
  await expect(stamp).toHaveText('00:00:03');
  expect((await calls()).filter(c=>c.command==='submit_execution')).toHaveLength(2);
  expect(errors).toEqual([]);
});

test('Checkpoints: a busy command keeps its draft, absolute paths queue and idle commands require written', async ({ page }, info) => {
  const { errors, input, queue, chat, action, calls, send, finish } = await desktopQueue(page);
  await send('A：检查任务');
  await expect(action('stop')).toBeVisible();
  await expect(page.locator('[data-area=main]')).toContainText('运行中');
  await page.setViewportSize({ width: 320, height: 710 });
  const draft = '/compact 保留测试结果和路径 ' + 'long-folder-name/'.repeat(5);
  await input.fill(draft); await input.press('Enter');
  const toast = chat.locator('[data-role=chat-toast]');
  await expect(toast).toHaveText('本区有未结束的任务，输入已保留。');
  await expect(toast).toHaveCSS('opacity', '1');
  await expect(input).toHaveValue(draft); await expect(input).toBeEditable();
  await expect(queue.locator('li')).toHaveCount(1); await action('stop').hover();
  expect(await chat.locator('body').evaluate(el => el.scrollWidth - el.clientWidth)).toBeLessThanOrEqual(1);
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('command-draft.png') });
  const path = '/Users/fixture/test-1/example.png再看下这个';
  await send(path); await expect(queue.locator('[data-state=waiting]')).toHaveText(/example\.png再看下这个/);
  await finish('succeeded'); await expect(queue.locator('[data-state=running]')).toContainText(path);
  await expect.poll(async () => (await calls()).filter(c => c.command === 'watch_execution').length).toBe(2);
  await finish('succeeded'); await expect(queue).toBeHidden();
  await send('/cost'); await expect(action('stop')).toBeVisible();
  expect((await calls()).filter(c => c.command === 'submit_execution').map(c => c.input.text)).toEqual(['A：检查任务', draft, path, '/cost']);
  expect(errors).toEqual([]);
});

for (const text of ['/review', '/team:plan details']) {
  test(`Checkpoints: a saved or claimed receipt must not clear ${text}`, async ({ page }) => {
    const { input, chat, calls, errors } = await desktopQueue(page);
    await input.fill(text); await chat.locator('[data-role=send]').click();
    await expect(chat.locator('[data-role=chat-toast]')).toContainText('结果不明');
    await expect(input).toHaveValue(text);
    expect((await calls()).filter(c => c.command === 'submit_execution')).toHaveLength(1);
    expect(errors).toEqual([]);
  });
}

test('FIFO: a queue that waits for a phone says why it stays paused and takes one click at a time', async ({ page }, info) => {
  const { errors, queue, chat, action, calls, send, finish } = await desktopQueue(page);
  await send('A：整理测试结果'); await send('B：来自手机的任务');
  await action('pause').click(); await finish('succeeded');
  await expect(action('pause')).toHaveText('继续'); await expect(action('stop')).toHaveCount(0);
  await page.evaluate(() => {
    const fifo = Reflect.get(window, 'fifo');
    fifo.phone = () => new Promise((_, refuse) => { fifo.refuse = refuse; });
  });
  const toast = chat.locator('[data-role=chat-toast]');
  const continued = async () => (await calls()).filter(c => c.command === 'change_queue' && c.change.action === 'resume').length;
  for (const [n, message] of ['此任务来自手机，连接手机后才能继续。', '未及时收到手机连接的确认，队列仍暂停。请重试。'].entries()) {
    await action('pause').click(); await action('pause').click();
    await expect.poll(continued).toBe(n + 1);
    if (n) await page.setViewportSize({ width: 320, height: 710 });
    await page.evaluate(text => Reflect.get(window, 'fifo').refuse(text), message);
    await expect(toast).toHaveText(message); await expect(toast).toHaveCSS('opacity', '1');
    await expect(action('pause')).toHaveText('继续'); await expect(queue.locator('li')).toHaveAttribute('data-state', 'waiting');
    expect(await chat.locator('body').evaluate(el => el.scrollWidth - el.clientWidth)).toBeLessThanOrEqual(1);
    if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath(`phone-${n}.png`) });
  }
  await page.evaluate(() => { Reflect.get(window, 'fifo').phone = undefined; });
  await action('pause').click(); await expect(queue.locator('[data-state=running]')).toContainText('B：来自手机的任务');
  expect(await continued()).toBe(3); expect(errors).toEqual([]);
});

test('FIFO: running Enter, edit across terminal, stale save, pause, remove and narrow controls', async ({ page }, info) => {
  const { errors, input, queue, chat, action, calls, send, finish } = await desktopQueue(page);
  await send('A：整理测试结果'); await send('B：核对窄屏布局'); await send('C：检查导航');
  await expect(action('stop')).toHaveCount(1);
  await action('toggle').click(); await expect(queue.locator('ol')).toBeHidden(); await action('toggle').click();
  await action('begin').first().click();
  const editor = queue.locator('textarea'); await editor.fill('B′：更新布局');
  await expect(page.locator('[data-area=main]')).toContainText('运行中');
  await action('save').hover();
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('fifo-edit.png') });
  await finish('succeeded'); await expect(action('stop')).toHaveCount(0); await expect(editor).toHaveValue('B′：更新布局');
  await expect(queue.locator('li').first()).toHaveAttribute('data-state', 'editing');
  await page.evaluate(() => Reflect.get(window, 'fifo').conflict());
  await action('save').click(); await expect(chat.locator('[data-role=chat-toast]')).toContainText('队列已变化');
  await expect(editor).toHaveValue('B′：更新布局');
  await action('save').click(); await expect(queue.locator('[data-state=running]')).toContainText('B′：更新布局');
  await action('pause').click(); await expect(action('pause')).toHaveText('继续'); await expect(action('stop')).toBeVisible();
  await finish('succeeded'); await expect(action('stop')).toHaveCount(0);
  await send('长内容-' + 'very-long-filename-'.repeat(12));
  await page.setViewportSize({ width: 320, height: 710 }); await page.emulateMedia({ colorScheme: 'light' });
  await action('begin').last().click(); await editor.fill('换行检查\n' + 'very-long-filename-'.repeat(10));
  await action('cancel').hover(); await expect(action('cancel')).toBeInViewport();
  expect(await queue.evaluate(el => el.scrollWidth - el.clientWidth)).toBeLessThanOrEqual(1);
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('fifo-narrow.png') });
  await editor.press('Escape'); await expect(editor).toHaveCount(0); await action('remove').last().click();
  await expect(queue.locator('li')).toHaveCount(1); await action('pause').click();
  await expect(queue.locator('[data-state=running]')).toContainText('C：检查导航');
  await expect(input).toHaveValue(''); await finish('succeeded'); await expect(queue).toBeHidden();
  const requests = await calls();
  expect(requests.filter(c => c.command === 'watch_execution')).toHaveLength(3);
  expect(requests.filter(c => c.command === 'submit_execution')).toHaveLength(4);
  expect(requests.filter(c => c.command === 'stop_execution')).toHaveLength(0);
  const edits = requests.filter(c => c.change?.action === 'save');
  expect(edits).toHaveLength(2); expect(edits[1].change.revision).toBe(2);
  expect(edits[1].change.editorId).toBe(requests.find(c => c.change?.action === 'begin').change.editorId);
  expect(errors).toEqual([]);
});

test('FIFO: a confirmed stop hands off to the queued message without another submit', async ({page}) => {
  const { send, calls, errors, action, input, queue, finish } = await desktopQueue(page, true);
  await send('正在执行的任务'); await send('排队的下一项'); await input.fill('未发送的草稿');
  await action('stop').click();
  await expect(queue.locator('[data-state=waiting]')).toContainText('排队的下一项');
  await finish('cancelled');
  await expect(queue.locator('[data-state=running]')).toContainText('排队的下一项');
  await expect(action('stop')).toBeEnabled();
  await expect.poll(async () => (await calls()).filter(c=>c.command==='watch_execution').length).toBe(2);
  const log = await calls();
  const watches = log.filter(c=>c.command==='watch_execution');
  expect(watches[0].execution.executionId).not.toBe(watches[1].execution.executionId);
  expect(log.filter(c=>c.command==='stop_execution').map(c=>c.execution)).toEqual([watches[0].execution]);
  expect(log.filter(c=>c.command==='submit_execution').map(c=>c.input.text)).toEqual(['正在执行的任务','排队的下一项']);
  expect(log.filter(c=>['change_queue','retry_runtime'].includes(c.command))).toHaveLength(0);
  await finish('succeeded'); await expect(queue).toBeHidden(); await expect(input).toHaveValue('未发送的草稿');
  expect(errors).toEqual([]);
});

test('FIFO: fast turn saved before watch is recovered once without another submission', async ({ page }) => {
  const { input, chat, queue, calls, errors } = await desktopQueue(page);
  await page.evaluate(() => Reflect.get(window, 'fifo').miss());
  await input.fill('快速任务'); await chat.locator('[data-role=send]').click();
  await expect(chat.locator('[data-id^="cli-reply-"]')).toHaveText('已保存的快速结果');
  await expect(queue).toBeHidden(); await expect(input).toBeEditable();
  expect((await calls()).map(row => row.command)).toEqual(['submit_execution', 'watch_execution']);
  expect(errors).toEqual([]);
});

test('FIFO: timed out submit queries the original ID once and leaves the new draft intact', async ({ page }) => {
  const { input, calls, errors, action } = await desktopQueue(page);
  await page.evaluate(() => Reflect.get(window, 'fifo').lose());
  await input.fill('A'); await input.press('Enter'); await input.fill('更新后的草稿');
  await expect.poll(async () => (await calls()).filter(c => c.command === 'lookup_submission').length, { timeout: 12000 }).toBe(1);
  await expect(action('stop')).toBeVisible(); await expect(input).toHaveValue('更新后的草稿');
  const rows = await calls();
  expect(rows.filter(c => c.command === 'submit_execution')).toHaveLength(1);
  expect(rows.find(c => c.command === 'lookup_submission').submissionId).toBe(rows[0].input.submissionId);
  expect(errors).toEqual([]);
});

for (const [language, label, prompt] of [
  ['en', 'Force continue', 'Continue'], ['zh-cn', '强制继续', '继续'], ['zh-tw', '強制繼續', '繼續'],
  ['ja', '強制続行', '続けてください'], ['ko', '강제 계속', '계속해 주세요'],
  ['fr', 'Forcer la reprise', 'Continuez'], ['de', 'Fortsetzen erzwingen', 'Bitte fortfahren'],
] as const) test(`FIFO: force continue uses the active UI language (${language})`, async ({page}, info) => {
  const { send, calls, errors, action, input, queue, chat, finish } = await desktopQueue(page, true, {language});
  await send('Original request'); await input.fill('Unsaved draft'); await finish('unknown');
  const force = action('hold');
  await expect(force).toHaveAccessibleName(label); await force.hover();
  expect(await force.getAttribute('title')).toContain(prompt);
  await page.setViewportSize({width:320,height:800}); await page.emulateMedia({colorScheme:'light'});
  await expect(force).toBeInViewport(); await force.press('Enter');
  await expect(queue.locator('[data-state=running]')).toContainText(prompt);
  await expect(chat.locator('[data-role=user]').last().getByText(prompt,{exact:true})).toBeVisible();
  await expect(input).toHaveValue('Unsaved draft');
  expect(await queue.evaluate(el=>el.scrollWidth-el.clientWidth)).toBeLessThanOrEqual(1);
  const changes = (await calls()).filter(c=>c.command==='change_queue').map(c=>c.change);
  expect(changes).toEqual([expect.objectContaining({action:'forceContinue',language})]);
  expect(changes[0]).not.toHaveProperty('text'); expect(changes[0]).not.toHaveProperty('attachments');
  if (language==='en') await page.screenshot({path:info.outputPath('force-english.png')});
  expect(errors).toEqual([]);
});

test('FIFO: force continue follows a language switch while review is open', async ({page}) => {
  const { send, finish, action, chat, calls, errors } = await desktopQueue(page, true, {language:'zh-cn'});
  await send('Original request'); await finish('unknown');
  await expect(action('hold')).toHaveText('强制继续');
  await page.locator('.gear-anchor > button').click(); await page.locator('[data-menu=settings]').click();
  await page.locator('[data-preference=language]').selectOption('en');
  await page.locator('.settings-segments').last().locator('button').last().click();
  await page.keyboard.press('Escape');
  await expect(action('hold')).toHaveText('Force continue');
  await expect(action('hold')).toHaveAttribute('title', /“Continue”/);
  await action('hold').click();
  await expect(chat.locator('[data-role=user]').last().getByText('Continue',{exact:true})).toBeVisible();
  expect((await calls()).filter(c=>c.command==='change_queue').map(c=>c.change.language)).toEqual(['en']);
  expect(errors).toEqual([]);
});

test('FIFO: force continue sends a single fixed follow-up ahead of waiting items, leaving the draft alone', async ({page}, info) => {
  const { send, calls, errors, action, input, queue, finish } = await desktopQueue(page, true);
  await send('只应出现一次的原文'); await send('第二个任务'); await input.fill('还没提交的草稿');
  await finish('unknown');
  const force = queue.getByRole('button', {name:'强制继续', exact:true});
  await expect(action('pause')).toHaveText('已核对，跳过该项并继续');
  await expect(force).toBeVisible(); await force.hover();
  await page.screenshot({path:info.outputPath('force.png')});
  await page.setViewportSize({width:320,height:800}); await page.emulateMedia({colorScheme:'light'});
  await expect(force).toBeInViewport(); await expect(action('pause')).toBeInViewport();
  expect(await queue.evaluate(el=>el.scrollWidth-el.clientWidth)).toBeLessThanOrEqual(1);
  await page.screenshot({path:info.outputPath('force-narrow.png')});
  await force.evaluate((node:HTMLButtonElement) => { node.click(); node.click(); });
  await expect(queue.locator('[data-state=running]')).toContainText('继续');
  await expect(queue.locator('[data-state=waiting]')).toContainText('第二个任务');
  await expect(input).toHaveValue('还没提交的草稿');
  await expect.poll(async () => (await calls()).filter(c=>c.command==='watch_execution').length).toBe(2);
  await finish('succeeded'); await expect(queue.locator('[data-state=running]')).toContainText('第二个任务');
  const log = await calls();
  expect(log.filter(c=>c.command==='change_queue').map(c=>c.change.action)).toEqual(['forceContinue']);
  expect(log.filter(c=>c.command==='submit_execution').map(c=>c.input.text)).toEqual(['只应出现一次的原文','第二个任务']);
  expect(log.find(c=>c.change)?.change).not.toHaveProperty('attachments');
  expect(errors).toEqual([]);
});

test('FIFO: navigation releases an edit lease; explicit unknown review does not masquerade as a normal resume', async ({ page }, info) => {
  const { send, calls, errors, action, queue, finish } = await desktopQueue(page);
  await send('A'); await send('B'); await action('begin').click(); await queue.locator('textarea').fill('未保存');
  await page.locator('[data-area=parallel]').click(); await expect(queue).toBeHidden();
  await page.locator('[data-area=main]').click(); await expect(queue).toContainText('B'); await expect(queue).not.toContainText('未保存');
  await expect(action('pause')).toHaveText('继续'); await expect(action('stop')).toBeVisible();
  await finish('unknown'); await expect(action('hold')).toBeVisible();
  await page.setViewportSize({ width: 320, height: 710 }); await action('hold').hover();
  await expect(queue.locator('[data-state=unknown]')).toBeInViewport({ ratio: 0.95 });
  expect(await queue.locator('.task-queue__title').evaluate(el => el.getBoundingClientRect().height)).toBeLessThan(25);
  expect(await queue.evaluate(el => el.scrollWidth - el.clientWidth)).toBeLessThanOrEqual(1);
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('fifo-review.png') });
  await action('pause').click(); await expect(queue.locator('[data-state=running]')).toContainText('B'); await expect(queue.locator('li')).toHaveCount(1);
  const rows = await calls();
  expect(rows.find(c => c.change?.action === 'detach').change.editorId).toBe(rows.find(c => c.change?.action === 'begin').change.editorId);
  expect(rows.find(c => c.change?.action === 'review').change.keepPaused).toBe(false);
  expect(rows.some(c => c.change?.action === 'forceContinue')).toBe(false);
  expect(errors).toEqual([]);
});
