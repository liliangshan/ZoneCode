import {test,expect} from '@playwright/test';
import {flowPage} from './flowAuthority';
import {languages} from '../../src/i18n/index.ts';

test.use({serviceWorkers:'block',screenshot:'off'});

for(const pause of ['stopped','noProgress'] as const){
  for(const choice of ['clear','continue'] as const)test(`Z67 ${pause} catch up then ${choice}`,async({page})=>{
    const ui=await flowPage(page,pause,{late:true});
    const {replace,kept,poll,record,base,shortcut,button,trigger,release,stats}=ui;
    await replace(true);
    await shortcut.press('Enter');
    const lag=await record('lag');
    expect(lag).toMatchObject({poll:base,version:base+1,trigger:0,owner:false,clear:false,resume:false,changes:0,watches:0});
    await button('dismiss').press('Enter');
    await poll();await poll();
    const caught=await record('catch-up');
    await kept();
    expect(caught).toMatchObject({poll:base+1,version:base+1,proof:true,owner:true,visible:true,trigger:1,reread:0,queries:1,changes:0,watches:0});
    await expect(ui.action('remove')).toHaveCount(0);
    await trigger.hover();await trigger.press('Enter');
    await release('submit');
    expect(await record('late')).toMatchObject({late:1,clear:true,resume:true,queries:1,changes:0,watches:0});
    await button(choice).press('Enter');await kept(false);
    await expect.poll(stats).toMatchObject({queries:2,changes:1,action:choice==='clear'?'clearFlow':'resumeFlow',watches:Number(choice==='continue')});
    await record(choice);
  });

  test(`Z67 ${pause} ahead invalidates old dialog before read and after new proof`,async({page})=>{
    const ui=await flowPage(page,pause);
    const {trigger,button,base,hold,waitFor,release,version,poll,record,kept,input}=ui;
    await ui.replace();await expect(trigger).toBeVisible();await trigger.press('Enter');
    expect(await record('aligned')).toMatchObject({clear:true,resume:true,proof:true,owner:true,visible:true,queries:1});
    await hold('read');await hold('query');await version(base+1);await poll();await waitFor('read');
    expect.soft(await record('ahead')).toMatchObject({poll:base+1,version:base,trigger:0,visible:false,proof:false,owner:false,clear:false,resume:false});
    await release('read');await waitFor('query');
    expect.soft(await record('reading')).toMatchObject({version:base+1,trigger:0,owner:false,clear:false,resume:false,queries:2});
    await release('query');await expect(trigger).toBeVisible();
    expect.soft(await record('renewed')).toMatchObject({owner:true,visible:true,proof:true,clear:false,resume:false,queries:2});
    // A queued renderer choice cannot be silently rebound to the successor version.
    await input.evaluate(()=>Reflect.get(window,'oldChoice')('continue'));
    if(await ui.dialog.isVisible())await button('dismiss').press('Enter');
    await trigger.press('Enter');await expect(button('continue')).toBeEnabled();await button('dismiss').click();
    await kept();expect(await record('stale-choice')).toMatchObject({changes:0,watches:0,queries:2});
  });

  test(`Z67 ${pause} failure is manual even on unchanged polls`,async({page})=>{
    const {failure,replace,kept,trigger,action,stats,record,poll,hold,release,button}=await flowPage(page,pause);
    await failure(true);await replace();const read=action('reconnect');await expect(read).toBeVisible();
    const before=await stats();await failure(false);await poll();await poll();await poll({outcome:'cancelled'});await poll({outcome:null});
    expect(await stats()).toMatchObject({queries:1,reads:before.reads,watches:0,changes:0});
    await hold('query');await read.press('Enter');await expect(read).toHaveCount(0);
    expect(await record('manual-pending')).toMatchObject({owner:false,trigger:0,changes:0,queries:2});
    await release('query');await expect(trigger).toBeVisible();await trigger.press('Enter');
    expect(await record('manual')).toMatchObject({clear:true,resume:true,owner:true,queries:2,changes:0,watches:0});
    await button('dismiss').press('Enter');await kept();
  });
}

test('Z67 stale lookup after another generation cannot authorize or erase',async({page})=>{
  const ui=await flowPage(page,'stopped');
  const {hold,replace,waitFor,release,poll,record,trigger,button}=ui;
  await hold('query');await replace();await waitFor('query');
  await poll({failed:true});await replace();
  expect(await record('generation-pending')).toMatchObject({owner:false,visible:false,queries:1,retries:2});
  await release('query');await expect(trigger).toBeVisible();await trigger.press('Enter');
  expect(await record('generation-current')).toMatchObject({queries:2,changes:0,watches:0,owner:true,clear:true,resume:true});
  await button('dismiss').click();await ui.kept();
});

test('Z67 legacy failed tail copies but cannot promise removal',async({page})=>{
  const {replace,kept,queue,record,trigger,stats}=await flowPage(page,'stopped',{legacy:true});
  await replace();await expect(trigger).toBeVisible();
  const row=queue.locator('li[data-state=failed]'),remove=row.locator('[data-queue-action=remove]');
  await row.locator('[data-queue-action=copy]').press('Enter');await expect.poll(stats).toMatchObject({copies:1});
  const count=await remove.count();if(count)await remove.press('Enter');
  await kept();expect(await record('legacy')).toMatchObject({queries:1,copies:1,changes:0,watches:0});
  expect(count).toBe(0);
});

test('Z67 broken attachment head remains removable, not the waiting tail',async({page})=>{
  const {replace,kept,queue,record,action,shortcut,button}=await flowPage(page,'attachment',{tail:true});
  await replace();await expect(action('remove')).toHaveCount(1);
  await expect(queue.locator('li').first().locator('[data-queue-action=remove]')).toHaveCount(1);
  await expect(action('begin')).toHaveCount(0);await expect(action('pause')).toHaveCount(0);
  await shortcut.press('Enter');expect(await record('attachment')).toMatchObject({owner:true,clear:false,resume:false,queries:1,changes:0,watches:0});
  await button('dismiss').press('Enter');await action('remove').press('Enter');await kept(false);
  expect(await record('removed')).toMatchObject({queries:2,changes:1,action:'remove',watches:0});
});

test('Z67 review decision is not a restore grant',async({page})=>{
  const {replace,kept,record,action,shortcut,button}=await flowPage(page,'review');
  await replace();await expect(action('retry-step')).toBeVisible();await expect(action('hold')).toBeVisible();
  await expect(action('remove')).toHaveCount(0);await shortcut.press('Enter');
  expect(await record('review')).toMatchObject({owner:false,clear:false,resume:false,queries:1,changes:0,watches:0});
  await button('dismiss').press('Enter');await kept();
});

// Fault injection only. An isolated context jump, a lone unknown flag or a new
// execution without a new claim is not evidence of a reachable native transition.
for(const field of ['context','outcome','execution','version'] as const)test(`Z67 isolated ${field} authority control`,async({page})=>{
  const {replace,kept,record,trigger,poll,base,button,stats}=await flowPage(page,'stopped');
  await replace();await expect(trigger).toBeVisible();await trigger.press('Enter');
  await poll(field==='context'?{context:5}:field==='outcome'?{outcome:'unknown'}:field==='execution'?{execution:true}:{version:base-1});
  const changed=await record(field);expect(changed).toMatchObject({proof:false,owner:false,manage:false,queries:1});
  expect.soft(changed).toMatchObject({visible:false,trigger:0,clear:false,resume:false});
  if(await button('continue').isEnabled())await button('continue').press('Enter');else await button('dismiss').press('Enter');
  await kept();expect(await stats()).toMatchObject({changes:0,watches:0,queries:1});
  await poll();const current=await record('same-proof');expect(current).toMatchObject({proof:true,owner:true,queries:1,changes:0,watches:0});
  expect.soft(current).toMatchObject({visible:true,trigger:1});
});

test('Z67 lookup timeout stays manual after a late response and a poll',async({page})=>{
  const {replace,kept,record,action,hold,release,waitFor,poll,trigger}=await flowPage(page,'noProgress');
  await hold('query');await replace();await waitFor('query');
  await page.evaluate(()=>Reflect.get(window,'tickFlow')(5000));
  await expect(action('reconnect')).toBeVisible();await release('query');await poll();
  expect(await record('timeout')).toMatchObject({manual:true,queries:1,changes:0,watches:0,trigger:0});
  await action('reconnect').press('Enter');await expect(trigger).toBeVisible();await kept();
  expect(await record('timeout-read')).toMatchObject({queries:2,changes:0,watches:0,reread:0});
});

test('Z67 stale version response is discarded while a newer read wins',async({page})=>{
  const {replace,hold,waitFor,release,poll,version,base,record,kept,trigger}=await flowPage(page,'stopped');
  await hold('query');await replace();await waitFor('query');
  await version(base+1);await poll();
  expect(await record('old-pending')).toMatchObject({version:base+1,owner:false,queries:1,trigger:0});
  await release('query');await expect(trigger).toBeVisible();await kept();
  expect(await record('old-returned')).toMatchObject({owner:true,queries:2,changes:0,watches:0});
});

test('Z67 confirmed read fails only after catch-up and requires the user',async({page})=>{
  const {failure,replace,kept,trigger,action,record,poll,stats}=await flowPage(page,'noProgress');
  await failure(true);await replace(true);const lag=await record('waiting-poll');
  await poll();await expect(action('reconnect')).toBeVisible();
  await failure(false);await poll();await poll();
  expect(await record('failed-once')).toMatchObject({queries:1,reread:1,trigger:0,changes:0});
  await action('reconnect').press('Enter');await expect(trigger).toBeVisible();await kept();
  expect(await stats()).toMatchObject({queries:2,changes:0,watches:0});
  expect(lag.queries).toBe(0);
});

test('Z67 open menu across language, generation and area changes',async({page})=>{
  const {replace,kept,trigger,button,input,dialog,poll,record,stats,chips,draft,held}=await flowPage(page,'noProgress',{late:true});
  await replace();await trigger.press('Enter');await expect(button('continue')).toBeEnabled();
  await page.locator('.gear-anchor > button').press('Enter');await page.locator('[data-menu=settings]').press('Enter');
  await page.locator('[data-preference=language]').selectOption('de');await expect(button('continue')).toHaveText('Fortsetzen');
  await page.keyboard.press('Escape');await kept();
  await poll({failed:true});
  expect.soft(await record('failed-slot')).toMatchObject({owner:false,trigger:0,clear:false,resume:false});
  await replace();await expect(trigger).toBeVisible();
  await page.evaluate(()=>Reflect.get(window,'probe67').gates.get('submit')());
  expect.soft(await record('new-generation')).toMatchObject({late:1,owner:true,clear:false,resume:false,queries:2,changes:0,watches:0});
  await input.evaluate(()=>Reflect.get(window,'oldChoice')('clear'));
  await button('dismiss').press('Enter');await expect(dialog).not.toBeVisible();await kept();
  await page.locator('[data-area=parallel]').click();await expect(input).toHaveValue('');await expect(chips).toHaveCount(0);
  await page.locator('[data-area=main]').click();await expect(input).toHaveValue(draft);await expect(chips).toHaveCount(1);
  await expect(trigger).toBeVisible();await expect(held).toHaveCount(1);
  expect(await stats()).toMatchObject({submits:1,queries:3,changes:0,watches:0,stale:0});
  await record('return');
});

test('Z67 legacy row outside pending recovery still offers only copy',async({page})=>{
  const {replace,queue,trigger,button,stats,kept,input}=await flowPage(page,'stopped',{legacy:true});
  await replace();await trigger.press('Enter');await button('clear').press('Enter');await kept(false);
  const row=queue.locator('li[data-state=failed]');
  await row.locator('[data-queue-action=copy]').press('Enter');await expect.poll(stats).toMatchObject({copies:1});
  const remove=row.locator('[data-queue-action=remove]');
  const offered=await remove.count();
  await input.evaluate(()=>Reflect.get(window,'oldRemove')());
  const {changes,copies,stale}=await stats();console.log('Z67:'+JSON.stringify({label:'legacy-only',offered,changes,copies,stale}));
  expect({offered,changes,copies,stale}).toEqual({offered:0,changes:1,copies:1,stale:0});
});

for(const language of Object.keys(languages))test(`Z67 desktop reference ${language}`,async({page},info)=>{
  const ui=await flowPage(page,'noProgress',{language});
  const {replace,trigger,chat,queue,action,button,dialog,input,record,kept}=ui;
  await replace();await expect(trigger).toBeVisible();
  const row=queue.locator('li[data-state=waiting]'),panel=chat.locator('[data-role=task-flow-todo-panel]');
  const model=chat.locator('[data-role=composer-normal-chip]');
  await action('toggle').press('Enter');await expect(row).toBeHidden();await action('toggle').press('Enter');
  await panel.locator('button').first().click();await expect(panel.locator('button').first()).toHaveAttribute('aria-expanded','true');
  await panel.locator('button').first().click();
  for(const width of [760,320])for(const theme of ['light','dark'] as const){
    await page.setViewportSize({width:width===320?320:1310,height:880});await page.emulateMedia({colorScheme:theme});
    await expect(chat.locator('html')).toHaveAttribute('lang',language);await expect(chat.locator('html')).toHaveAttribute('data-theme',theme);
    await expect.poll(()=>chat.locator('[data-chat-view]').evaluate(e=>e.clientWidth)).toBe(width);
    await model.hover();await expect(model).toHaveAttribute('title',/Long local model/);
    await row.hover();await trigger.hover();await expect(trigger).toBeInViewport({ratio:1});
    const capture=language==='de'&&width===320&&theme==='light' || language==='zh-cn'&&width===760&&theme==='dark';
    if(capture)await queue.screenshot({path:info.outputPath(`queue-${width}.png`),animations:'disabled'});
    await trigger.focus();await trigger.press('Enter');await expect(dialog).toBeVisible();
    await expect(button('progress')).toHaveText('0/2');
    for(const key of ['dismiss','clear','continue']){
      const b=button(key);await b.hover();await expect(b).toBeEnabled();await expect(b).toBeInViewport({ratio:1});await expect(b).toHaveAccessibleName(/.+/);
    }
    const metrics=await dialog.evaluate(el=>{
      const css=(s:string)=>getComputedStyle(el.ownerDocument.querySelector(s)!);
      const row=css('.task-queue li'),btn=css('.task-restore__btn'),body=css('.task-restore__body');
      const overflow=Math.max(...Array.from(el.ownerDocument.querySelectorAll('html,[data-chat-view],.task-queue,.task-queue__bar,.task-queue li,[data-role=task-flow-todo-panel],.task-restore[open],.task-restore__body,.task-restore__desc,.task-restore__footer'),e=>e.scrollWidth-e.clientWidth));
      return {row:[row.fontSize,row.borderTopWidth,row.paddingTop,row.alignItems],modal:[getComputedStyle(el).borderTopWidth,btn.height,btn.borderTopWidth,css('.task-restore__footer').justifyContent],space:[btn.fontSize,btn.paddingLeft,body.paddingLeft,body.gap],overflow};
    });
    expect(metrics.row).toEqual(['12px','0px','0px','flex-start']);expect(metrics.modal).toEqual(['1px','30px','1px','flex-end']);
    expect(metrics.overflow).toBeLessThanOrEqual(1);
    expect(await button('name').evaluate(e=>e.scrollWidth>e.clientWidth&&getComputedStyle(e).textOverflow==='ellipsis')).toBe(true);
    if(capture)await dialog.screenshot({path:info.outputPath(`restore-${width}.png`),animations:'disabled'});
    await button('dismiss').press('Enter');await expect(trigger).toBeFocused();await kept();
    const selection=await input.evaluate((e:HTMLTextAreaElement)=>[e.selectionStart,e.selectionEnd,e.selectionDirection]);
    expect(selection).toEqual([2,8,'backward']);
    console.log('Z67:'+JSON.stringify({label:'layout',language,width,theme,metrics}));
  }
  expect(await record('layout-end')).toMatchObject({queries:1,changes:0,submits:1,watches:0});
});
