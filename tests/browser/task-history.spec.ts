import { test, expect } from '@playwright/test';
import { desktopQueue } from './desktopQueue';

for (const [language,reason,badge] of [
  ['zh-cn','已结束补报 · 目录已交由其他应用或电脑管理','已完成'],['zh-tw','已結束補報 · 目錄已交由其他應用程式或電腦管理','已完成'],
  ['de','Nachmeldung beendet · Ein anderes Programm','Erledigt'],['en','Reporting ended · Another app','Completed'],
  ['fr','Envoi arrêté · Dossier repris','Terminé'],['ja','再送を終了 · 別のアプリ','完了'],['ko','재전송 종료 · 다른 앱','완료'],
] as const) test(`task history: ended reporting remains read only (${language})`,async({page},info)=>{
  const {chat,input,calls,errors}=await desktopQueue(page,false,{language});
  await page.evaluate(()=>Reflect.get(window,'fifo').ended=['moved','revoked','otherAccount','identity','target','unclear','unproven','signedOut','unknown']);
  await input.fill('保留草稿');
  await chat.locator('[data-i18n=taskHistory]').click();
  const dialog=chat.locator('[data-role=task-history]'),rows=dialog.locator('[data-entry]');
  await expect(dialog.locator('.task-history__delivery')).toHaveCount(9);
  await expect(rows.nth(9).locator('.task-history__delivery')).toHaveCount(0);
  await expect(rows.first()).toContainText(reason);
  await expect(rows.first().locator('.task-queue__badge')).toHaveText(badge);
  for(const width of [1310,460,320]){
    await page.setViewportSize({width,height:800});await page.emulateMedia({colorScheme:width===320?'dark':'light'});
    await rows.first().hover();await rows.first().focus();
    expect(await dialog.evaluate(el=>[el,...el.querySelectorAll('.task-history__delivery,.task-history__entry')].every(e=>e.scrollWidth<=e.clientWidth+1))).toBe(true);
    if(info.project.name==='chromium')await dialog.screenshot({path:info.outputPath(`ended-${width}-${language}.png`)});
  }
  await rows.first().press('Enter');await expect(dialog).toContainText('结论 entry-0');
  await expect(rows.first()).toContainText(reason);
  await page.keyboard.press('Escape');await page.keyboard.press('Escape');await expect(input).toHaveValue('保留草稿');
  expect((await calls()).filter(c=>!['list_task_history','read_task_detail','cancel_task_history'].includes(c.command))).toEqual([]);
  expect(errors).toEqual([]);
});

test('Z09 reviewed gaps and truncation are independent read-only notices',async({page},info)=>{
  const {chat,input,calls,errors}=await desktopQueue(page);
  await input.fill('保留草稿');
  await page.evaluate(()=>Reflect.get(window,'fifo').gap=true);
  await chat.locator('[data-i18n=taskHistory]').click();
  const dialog=chat.locator('[data-role=task-history]'),rows=dialog.locator('[data-entry]');
  for(const i of [0,1]){
    await rows.nth(i).click();
    const box=rows.nth(i).locator('..');
    await expect(box).toContainText('部分执行没有保存回复');
    await expect(box.getByText('内容已截断',{exact:true})).toHaveCount(i);
    const copy=box.locator('.task-history__copy');await expect(copy).toHaveCount(4);
    await expect(copy.last()).toHaveText(i?'复制已保存部分':'复制');
    for(const width of [760,320]){
      await page.setViewportSize({width:width===760?1310:320,height:820});
      await page.emulateMedia({colorScheme:width===320?'light':'dark'});
      await copy.first().hover();
      expect(await dialog.evaluate(el=>{const v=el.closest('[data-chat-view]')!;return [v.clientWidth,el.scrollWidth-el.clientWidth];})).toEqual([width,0]);
      if(i && info.project.name==='chromium')await page.screenshot({path:info.outputPath(`gap-${width}.png`)});
    }
    await copy.last().click();await expect.poll(()=>page.evaluate(()=>Reflect.get(window,'fifo').copied)).toBe(`结论 entry-${i}`);
    await rows.nth(i).click();
  }
  await page.keyboard.press('Escape');await expect(input).toHaveValue('保留草稿');
  expect((await calls()).filter(c=>!['read_task_detail','list_task_history','cancel_task_history'].includes(c.command))).toEqual([]);
  expect(errors).toEqual([]);
});

test('task history: snapshot paging, stale replies, segmented copy and focus', async ({page},info)=>{
  const {input,chat,calls,errors}=await desktopQueue(page);
  const open=chat.locator('[data-i18n=taskHistory]'), dialog=chat.locator('[data-role=task-history]');
  await input.fill('不发送的草稿');
  await expect(open).toBeVisible(); await open.hover(); await open.click();
  const rows=dialog.locator('[data-entry]'), next=dialog.getByRole('button',{name:'下一页'});
  await expect(rows).toHaveCount(10); await rows.first().hover();
  if(info.project.name==='chromium') await page.screenshot({path:info.outputPath('history-list.png')});
  await next.click(); await expect(rows.first()).toContainText('任务 10'); await next.click(); await expect(rows).toHaveCount(1);
  await expect(next).toBeDisabled();
  for(const n of [10,0]) { await dialog.getByRole('button',{name:'上一页'}).click(); await expect(rows.first()).toContainText(`任务 ${n} ·`); }
  await page.evaluate(()=>{Reflect.get(window,'fifo').hold='entry-0';});
  await rows.first().click(); await expect(dialog).toContainText('读取中');
  await rows.nth(1).click(); await expect(dialog).toContainText('结论 entry-1');
  await page.evaluate(()=>Reflect.get(window,'fifo').release());
  await page.setViewportSize({width:320,height:780}); await page.emulateMedia({colorScheme:'light'});
  const copy=dialog.getByRole('button',{name:'复制已保存部分'});
  await expect(copy).toHaveCount(4);
  for (const [i,text] of ['原文 entry-1','步骤一','步骤二','结论 entry-1'].entries()) {
    await copy.nth(i).click(); await expect.poll(()=>page.evaluate(()=>Reflect.get(window,'fifo').copied)).toBe(text);
  }
  await expect(dialog).not.toContainText('结论 entry-0');
  expect(await dialog.evaluate(d=>d.scrollWidth<=d.clientWidth)).toBe(true);
  if(info.project.name==='chromium') await page.screenshot({path:info.outputPath('history-detail.png')});
  await page.keyboard.press('Escape'); await expect(rows.nth(1)).toBeFocused();
  await page.keyboard.press('Escape'); await expect(open).toBeFocused();
  await expect(input).toHaveValue('不发送的草稿'); expect(errors).toEqual([]);
  expect((await calls()).filter(m=>/submit_execution|change_queue|change_conversation/.test(m.command))).toEqual([]);
});

test('task history: batch targeting, retry and offline clipboard failure stay read only',async({page},info)=>{
  const {queue,action,chat,send,finish,calls,input,errors}=await desktopQueue(page);
  await page.evaluate(()=>Object.assign(Reflect.get(window,'fifo'),{withBatch:true,fullDetails:true}));
  await send('任务甲');await send('任务乙');await finish('succeeded');await expect(action('detail')).toHaveCount(1);
  await finish('succeeded');await expect(action('detail')).toHaveCount(2);
  await input.fill('保留');
  const ids=await queue.locator('li').evaluateAll(nodes=>nodes.map(n=>n.dataset.itemId));
  await page.evaluate(hold=>{Reflect.get(window,'fifo').hold=hold;},ids[0]);
  await action('detail').first().click();await expect(queue).toContainText('读取中');
  await page.evaluate(()=>{Reflect.get(window,'fifo').failQuery=true;});
  await action('detail').last().click();await expect(queue).toContainText('读取失败');
  await queue.getByRole('button',{name:'重试'}).click();await expect(queue).toContainText(`结论 ${ids[1]}`);
  await page.evaluate(()=>Reflect.get(window,'fifo').release());
  const detail=queue.locator('.task-queue__detail:visible');
  await expect(detail).toHaveCount(1);await expect(detail).not.toContainText(`结论 ${ids[0]}`);
  const copies=detail.locator('.task-history__copy');
  await copies.last().click();await expect.poll(()=>page.evaluate(()=>Reflect.get(window,'fifo').copied)).toBe(`结论 ${ids[1]}`);
  await page.evaluate(()=>Object.defineProperty(navigator,'clipboard',{value:{writeText:async()=>{throw Error('fixture');}}}));
  await copies.nth(1).click();await expect(detail.locator('.task-history__feedback:not(:empty)')).toHaveCount(1);
  await expect(detail).not.toContainText('复制成功');await expect(detail).toContainText('失败');
  if(info.project.name==='chromium') await page.screenshot({path:info.outputPath('batch-detail.png')});
  await copies.nth(1).press('Escape');await expect(action('detail').last()).toBeFocused();await expect(detail).toHaveCount(0);
  await expect(input).toHaveValue('保留');
  const reads=(await calls()).filter(c=>c.command==='read_task_detail');
  expect(reads).toHaveLength(3);expect(reads[2].target).toMatchObject({chatArea:'main',generation:9,kind:'batch',itemId:ids[1]});
  expect(reads[2].target.executionId).toBeTruthy();expect(reads[2].target).toEqual(reads[1].target);
  expect((await calls()).filter(c=>c.command==='submit_execution')).toHaveLength(2);expect(errors).toEqual([]);
  await expect(chat.locator('[data-i18n=taskHistory]')).toBeVisible();
});

test('task history: timeout, retry, close and area switch invalidate earlier queries',async({page})=>{
  const {chat,calls,errors}=await desktopQueue(page);
  const open=chat.locator('[data-i18n=taskHistory]'), dialog=chat.locator('[data-role=task-history]');
  const row=dialog.locator('[data-entry]').first();
  const hold=()=>page.evaluate(()=>{Reflect.get(window,'fifo').hold='entry-0';});
  const release=()=>page.evaluate(()=>{const h=Reflect.get(window,'fifo');h.hold=null;h.release();});
  await hold();await open.click();await row.click();
  await expect(dialog.getByText('读取超时',{exact:false})).toHaveCount(1,{timeout:13000});
  await release();await expect(dialog.locator('pre')).toHaveCount(0);
  await dialog.getByRole('button',{name:'重试'}).click();await expect(dialog).toContainText('结论 entry-0');
  await row.click();await hold();await row.click();await expect(dialog).toContainText('读取中');
  await dialog.getByRole('button',{name:'关闭'}).click();await expect(dialog).toHaveCount(0);
  await open.click();await expect(row).toBeVisible();await release();await expect(dialog.locator('pre')).toHaveCount(0);
  await hold();await row.click();await expect(dialog).toContainText('读取中');
  await page.locator('[data-area=parallel]').click();await expect(dialog).toHaveCount(0);await release();
  expect((await calls()).filter(c=>c.command==='read_task_detail')).toHaveLength(4);
  expect((await calls()).filter(c=>c.command==='cancel_task_history')).toHaveLength(2);
  expect((await calls()).filter(c=>c.command==='submit_execution')).toHaveLength(0);expect(errors).toEqual([]);
});

test('task history: missing, invalid, no final, code scrolling and late pages',async({page},info)=>{
  const {chat,calls,errors}=await desktopQueue(page);
  const open=chat.locator('[data-i18n=taskHistory]'), dialog=chat.locator('[data-role=task-history]');
  const rows=dialog.locator('[data-entry]');
  await open.press('Enter');await expect(rows).toHaveCount(10);
  for(const [i,mode,label] of [[0,'invalid','详情校验失败'],[1,'missing','原记录缺失'],[2,'unavailable','详情不可用'],[3,'skipped','已核对并跳过，结果未知']] as const){
    await page.evaluate(mode=>{Reflect.get(window,'fifo').mode=mode;},mode);
    await rows.nth(i).click();await expect(dialog).toContainText(label);await expect(dialog.locator('pre')).toHaveCount(0);
  }
  await page.evaluate(()=>Object.assign(Reflect.get(window,'fifo'),{mode:null,noAnswer:true}));
  await rows.nth(4).click();await expect(dialog).toContainText('无最终答复');await expect(dialog.locator('.task-history__copy')).toHaveCount(3);
  await page.evaluate(()=>Object.assign(Reflect.get(window,'fifo'),{noAnswer:false,hold:'entry-5'}));
  await rows.nth(5).click();await expect(dialog).toContainText('读取中');await dialog.getByRole('button',{name:'下一页'}).click();
  await expect(rows.first()).toContainText('任务 10');await page.evaluate(()=>Reflect.get(window,'fifo').release());
  await expect(dialog).not.toContainText('结论 entry-5');
  await page.evaluate(()=>{Reflect.get(window,'fifo').code=true;});
  await rows.first().press('Space');const code=dialog.locator('pre[data-code]');await expect(code).toHaveCount(1);
  for(const width of [760,320]) for(const colorScheme of ['light','dark'] as const){
    await page.setViewportSize({width:width===760?1310:320,height:850}); await page.emulateMedia({colorScheme});
    await expect.poll(()=>chat.locator('[data-chat-view]').evaluate(el=>el.clientWidth)).toBe(width);
    await code.scrollIntoViewIfNeeded();
    const geometry=await code.evaluate(el=>{const view=el.closest('[data-chat-view]')!;const list=el.closest('.task-history__list')!;return [el.scrollWidth>el.clientWidth,view.scrollWidth-view.clientWidth,list.scrollWidth-list.clientWidth];});
    console.log('task history',width,colorScheme,geometry);expect(geometry).toEqual([true,0,0]);
    if(info.project.name==='chromium'&&width===760&&colorScheme==='light')await page.screenshot({path:info.outputPath('history-code.png')});
  }
  await page.keyboard.press('Escape'); await page.keyboard.press('Escape');await expect(dialog).toHaveCount(0);
  expect((await calls()).filter(c=>c.command==='list_task_history')).toHaveLength(2);expect(errors).toEqual([]);
});
