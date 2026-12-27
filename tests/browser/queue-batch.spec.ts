import { test, expect } from '@playwright/test';
import { desktopQueue } from './desktopQueue';

test('queue batch: compare the checklist with native todos in the same chat', async ({page},info) => {
  const {queue,chat,action,send,finish,errors} = await desktopQueue(page,true);
  const titles = ['检查项目环境和测试条件','搭建本地测试环境','连接并显示远程画面','保存连接凭据','传输文件并显示进度','核对多窗口行为','检查长文件名：'+'report-'.repeat(12)];
  await page.evaluate(titles => {
    const ipc = Reflect.get(window,'__TAURI_INTERNALS__'), invoke = ipc.invoke.bind(ipc);
    Reflect.get(window,'fifo').withBatch = true;
    ipc.invoke = async (cmd:string,args:any) => {
      const view = await invoke(cmd,args);
      if (cmd==='load_area' && view.queue.batch?.completed === 1) {
        view.nativeTodos = {format:1,projectId:view.projectId,queueId:view.queue.queueId,revision:1,contextGeneration:0,truncated:false,
          todos:titles.map((content,n)=>({content,status:n===0?'completed':n===1?'in_progress':'pending'}))};
      }
      return view;
    };
  }, titles);
  await page.setViewportSize({width:1550,height:930}); await page.emulateMedia({colorScheme:'light'});
  for (const title of titles) await send(title);
  await finish('succeeded');
  const todo = chat.locator('[data-role=claude-todo-panel]'), first = queue.locator('li').first();
  await expect(todo).toContainText('1/7'); await expect(queue.locator('.task-queue__count')).toHaveText('1/7');
  await expect(queue.locator('.task-queue__heading')).toHaveText('任务队列(1/7)');
  await expect(first.locator('.task-queue__text')).toHaveCSS('text-decoration-line','line-through');
  await expect(queue.locator('[data-state=running] .task-queue__dot')).toHaveCSS('animation-name','taskFlowTodoSpinner_07S1Yg');
  await expect(queue.locator('[data-state=waiting] .task-queue__dot').first()).toBeEmpty();
  const compare = () => queue.evaluate(el => {
    const reference = el.ownerDocument.querySelector('[data-role=claude-todo-panel]')!;
    const measure = (panel: Element, title: string, row: string, dot: string, text: string) => {
      const position = (selector:string) => Math.round(panel.querySelector(selector)!.getBoundingClientRect().left - panel.getBoundingClientRect().left);
      const line = getComputedStyle(panel.querySelector(row)!);
      return [position(title),position(dot),position(text),line.fontSize,line.lineHeight,line.minHeight,
        getComputedStyle(panel.querySelector(dot)!).width,getComputedStyle(panel).borderRadius];
    };
    return [measure(el,'.task-queue__title','li','.task-queue__dot','.task-queue__text'),
      measure(reference,'.claudeTodoTitle_07S1Yg','[role=listitem]','[role=img]','.claudeTodoItemTitle_07S1Yg')];
  });
  const [wide, reference] = await compare(); expect(wide).toEqual(reference);
  await page.screenshot({path:info.outputPath('compare.png')});
  await page.evaluate(()=>Reflect.get(window,'fifo').tick(new Date(2026,11,16,9,8,7).getTime(),1,8100));
  await expect(queue.locator('time')).toHaveText('09:08:07');
  const textLeft = await queue.locator('.task-queue__text').evaluateAll(rows=>rows.slice(0,3).map(el=>el.getBoundingClientRect().left));
  expect(new Set(textLeft).size).toBe(1);
  await first.hover(); await expect(first.locator('.task-queue__actions')).toHaveCSS('opacity','1');
  await page.screenshot({path:info.outputPath('compare-hover.png')});
  await expect(action('detail').first()).toHaveAttribute('title',/已处理/);
  await action('detail').first().focus(); await page.mouse.move(0,0);
  await expect(first.locator('.task-queue__actions')).toHaveCSS('opacity','1');
  await action('toggle').press('Space'); await expect(queue.locator('ol')).toBeHidden();
  await expect(todo.locator('[role=list]')).toBeVisible();
  await action('toggle').press('Enter'); await todo.getByRole('button').click();
  await expect(queue.locator('ol')).toBeVisible(); await expect(todo.locator('[role=list]')).toHaveCount(0);
  await todo.getByRole('button').click();
  await page.setViewportSize({width:320,height:850}); await page.emulateMedia({colorScheme:'dark'});
  const [narrow, narrowReference] = await compare(); expect(narrow).toEqual(narrowReference);
  const last = queue.locator('li').last(); await last.hover();
  await expect(last.locator('.task-queue__text')).toHaveAttribute('title',titles.at(-1)!);
  expect(await queue.evaluate(el=>el.scrollWidth-el.clientWidth)).toBeLessThanOrEqual(1);
  await page.screenshot({path:info.outputPath('compare-narrow.png')});
  expect(errors).toEqual([]);
});

test('queue batch: desktop retains a finished batch through a rejected save and remount', async ({page},info)=>{
  const {input,queue,chat,action,calls,errors,send,finish}=await desktopQueue(page);
  await page.evaluate(()=>{Reflect.get(window,'fifo').withBatch=true;});
  const count=queue.locator('.task-queue__count'), toggle=action('toggle');
  await send('A：准备参考图'); await send('B：生成预览'); await send('C：核对尺寸');
  await expect(count).toHaveText('0/3');
  await expect(action('stop')).toBeVisible();
  const first=await queue.getAttribute('data-batch');
  await page.evaluate(()=>Reflect.get(window,'fifo').tick(new Date(2026,11,16,9,8,7).getTime(),1,8100));
  await expect(queue.locator('time')).toHaveText('09:08:07');
  await expect(queue.getByRole('timer')).toHaveAccessibleName('最近模型响应: 09:08:07');
  await expect(queue.getByRole('timer')).toHaveAttribute('aria-live','off');
  await expect(queue.getByRole('progressbar')).toHaveAccessibleName(/0\/3/);
  await toggle.focus(); await toggle.press('Space');
  await expect(toggle).toContainText('A：准备参考图');
  await finish('succeeded'); await expect(count).toHaveText('1/3');
  await expect(toggle).toHaveAttribute('aria-expanded','false');
  await expect(toggle).toContainText('B：生成预览');
  await expect(action('stop')).toBeVisible(); await expect(action('pause')).toBeVisible();
  await toggle.press('Enter'); await action('detail').first().click();
  const detail=queue.locator('.task-queue__detail').first();
  await expect(detail).toContainText('已处理：A：准备参考图');
  await action('copy').first().click();
  await expect.poll(()=>page.evaluate(()=>Reflect.get(window,'fifo').copied)).toBe('已处理：A：准备参考图');
  await finish('succeeded'); await expect(count).toHaveText('2/3');
  await expect(detail).toBeVisible();
  await expect.poll(async()=>(await calls()).filter(c=>c.command==='watch_execution').length).toBe(3);
  await finish('succeeded'); await expect(toggle).toContainText('全部完成');
  await expect(count).toHaveText('3/3'); await expect(queue.locator('li')).toHaveCount(3);
  for (const key of ['begin','remove','pause','stop']) await expect(action(key)).toHaveCount(0);
  await action('detail').first().click();
  await page.setViewportSize({width:320,height:780}); await page.emulateMedia({colorScheme:'light'});
  await action('detail').last().hover();
  expect(await queue.locator('ol').evaluate(el=>el.scrollWidth-el.clientWidth)).toBeLessThanOrEqual(1);
  if(info.project.name==='chromium') await page.screenshot({path:info.outputPath('batch-success.png')});
  await toggle.click();
  await page.evaluate(()=>{Reflect.get(window,'fifo').failSave=true;});
  await input.fill('D：保留未保存草稿'); await input.press('Enter');
  await expect(chat.locator('[data-role=chat-toast]')).toContainText('磁盘空间不足');
  await expect(queue).toHaveAttribute('data-batch',first!); await expect(input).toHaveValue('D：保留未保存草稿');
  await page.setViewportSize({width:1120,height:780});
  await page.locator('[data-area=parallel]').click(); await expect(queue).toBeHidden();
  await page.locator('[data-area=main]').click(); await expect(count).toHaveText('3/3');
  await expect(toggle).toHaveAttribute('aria-expanded','false'); await expect(input).toHaveValue('D：保留未保存草稿');
  expect((await calls()).map(c=>c.command)).toEqual(['submit_execution','watch_execution','submit_execution','submit_execution','watch_execution','watch_execution','submit_execution']);
  await page.evaluate(()=>{Reflect.get(window,'fifo').failSave=false;});
  await input.press('Enter'); await expect(input).toHaveValue('');
  await expect(queue).not.toHaveAttribute('data-batch',first!);
  await expect(toggle).toHaveAttribute('aria-expanded','true'); await expect(count).toHaveText('0/1');
  await expect(queue.locator('.task-queue__sequence')).toHaveText('#1');
  await expect(queue.locator('li')).toHaveCount(1); await expect(queue).not.toContainText('已处理：A');
  expect(errors).toEqual([]);
});
