import { test, expect } from '@playwright/test';
import { desktop } from './executionDesktop';

// Keep this functional check in the normal suite. Timing and 200-turn runs are separate.
test('Z35 first resize after a hot return respects the saved reading position and bottom-follow choice', async ({ page }, info) => {
  const {chat,input,errors} = await desktop(page);
  await page.evaluate(() => {
    const ipc = Reflect.get(window,'__TAURI_INTERNALS__'), invoke = ipc.invoke;
    ipc.invoke = async (cmd:string,args:any) => {
      const view = await invoke(cmd,args);
      if (cmd === 'load_area' && args.chatArea === 'main') {
        view.messages = Array.from({length:48},(_,i)=>({id:`sample-${i}`,role:'assistant',createdAt:i+1,
          segments:[{id:'body',kind:'text',text:`**${i + 1}** · ` + 'Sample history. '.repeat(8)}]}));
      }
      return view;
    };
  });
  const list = chat.locator('[data-role=messages]');
  const marker = list.locator('[data-id=sample-20]');
  const settle = () => page.evaluate(async () => {
    for (let i=0;i<3;i++) await new Promise<void>(resolve=>requestAnimationFrame(()=>resolve()));
  });
  async function remount() {
    await page.locator('[data-area=parallel]').click();
    await expect(list.locator('[data-role=assistant]')).toHaveCount(0);
    await expect(input).toHaveValue('');
    await page.locator('[data-area=main]').click();
    await expect(list.locator('[data-role=assistant]')).toHaveCount(48);
    await settle();
  }
  await remount();
  await input.fill('draft');
  await input.evaluate((el:HTMLTextAreaElement)=>el.setSelectionRange(1,4,'backward'));
  const delta = [];
  for (const position of ['middle','top','bottom']) {
    const before = await marker.evaluate((el,pos)=>{
      const box = el.parentElement!;
      box.scrollTop = pos==='middle' ? box.scrollTop + el.getBoundingClientRect().top - box.getBoundingClientRect().top - 6 :
        pos==='bottom' ? box.scrollHeight : 0;
      return box.scrollTop;
    },position);
    if (position==='middle') await expect(marker).toBeInViewport();
    await settle();
    await remount();
    const after = await list.evaluate(el=>el.scrollTop);
    delta.push(after-before);
    await expect(input).toHaveValue('draft');
    expect(await input.evaluate((el:HTMLTextAreaElement)=>[el.selectionStart,el.selectionEnd,el.selectionDirection])).toEqual([1,4,'backward']);
    if (position==='middle') {
      await info.attach('z35-reading.png',{contentType:'image/png',body:await list.screenshot({animations:'disabled'})});
      await expect.soft(marker).toBeInViewport({timeout:1000});
    }
    expect.soft(Math.abs(after-before)).toBeLessThanOrEqual(1);
  }
  await info.attach('metrics',{contentType:'application/json',body:JSON.stringify({delta})});
  expect(await page.evaluate(()=>Reflect.get(window,'probe').calls.length)).toBe(0);
  expect(errors.length).toBe(0);
});
