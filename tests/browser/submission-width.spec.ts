import {test,expect} from '@playwright/test';
import { desktop } from './executionDesktop';
import {languages} from '../../src/i18n/index.ts';

// Compare with the same desktop queue's normal pause controls and Z19 review controls.
for(const language of Object.keys(languages)) test(`Z26 manual lookup keyboard and width ${language}`,async({page},info)=>{
  const {input,send,chat,action,errors,calls}=await desktop(page,language);
  await action('invalid');
  await input.fill('fixture-'.repeat(24));await send.click();
  const reload=chat.locator('[data-queue-action=reconnect]');
  await expect(reload).toBeVisible();
  for(const width of [760,320]) for(const theme of ['light','dark'] as const){
    await page.setViewportSize({width:width===320?320:1310,height:880});await page.emulateMedia({colorScheme:theme});
    await expect(chat.locator('html')).toHaveAttribute('lang',language);
    await expect(chat.locator('html')).toHaveAttribute('data-theme',theme);
    await expect.poll(()=>chat.locator('[data-chat-view]').evaluate(el=>el.clientWidth)).toBe(width);
    await reload.hover();await expect(reload).toHaveAccessibleName(/.+/);await expect(reload).toBeInViewport({ratio:1});
    const overflow=await chat.locator('html,[data-chat-view],.task-queue,.task-queue__bar,.task-queue__actions').evaluateAll(els=>Math.max(...els.map(el=>el.scrollWidth-el.clientWidth)));
    expect(overflow).toBeLessThanOrEqual(1);
    await expect(input).toHaveValue('fixture-'.repeat(24));await expect(send).toBeDisabled();
    if((language==='de'&&theme==='light'&&width===320)||(language==='zh-cn'&&theme==='dark'&&width===760)) {
      await page.screenshot({path:info.outputPath(`read-${width}.png`)});
    }
  }
  await reload.focus();await reload.press('Enter');
  await expect.poll(async()=> (await calls()).filter(c=>c.command==='lookup_submission').length).toBe(2);
  expect((await calls()).filter(c=>c.command!=='lookup_submission').map(c=>c.command)).toEqual(['submit_execution']);
  expect(errors).toEqual([]);
});
