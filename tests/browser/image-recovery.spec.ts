import { test, expect } from '@playwright/test';
import { languages } from '../../src/i18n/index.ts';
import { desktopQueue } from './desktopQueue';

// A worker completion has no pending composer submission. A page reload would hide stale locks.
for (const imageRecovery of ['claim', 'settlement', 'held'] as const) {
  for (const language of imageRecovery === 'settlement' ? Object.keys(languages) : ['zh-cn']) {
    test(`Z38 image ${imageRecovery} original mount ${language}`, async ({page}, info) => {
      const {input, action, queue, chat, calls, send, errors} = await desktopQueue(page, true, {language, imageRecovery});
      const original = await page.locator('iframe').elementHandle();
      const draft = 'fixture\nsecond line';
      await input.fill(draft);
      await page.evaluate(() => Reflect.get(window, 'fifo').failImage());
      const retry = page.locator('.area-row .retry');
      const notice = page.locator('.language-warning');
      const users = chat.locator('[data-role=messages] [data-role=user]');
      const decision = action('pause');
      const writes = async () => (await calls()).filter(call =>
        /^(retry_runtime|change_queue|submit_execution|watch_execution|lookup_submission|image_.*)$/.test(call.command));
      await expect(notice).toHaveCount(1);
      if (language === 'zh-cn') await expect(notice).toContainText('未自动重发');
      const needsRetry = imageRecovery !== 'held';
      const expected = needsRetry ? ['retry_runtime'] : [];
      if (needsRetry) {
        await expect(retry).toBeVisible();
        await expect(chat.locator('[data-role=send]')).toBeDisabled();
        await expect(queue.locator('[data-state=running],[data-state=dispatching]')).toHaveCount(0);
        await expect(decision).toHaveCount(0);
        expect(await writes()).toEqual([]);
        await retry.hover();
        if (language === 'zh-cn') {
          await page.screenshot({path:info.outputPath('pending.png'), clip:{x:0,y:0,width:830,height:242}});
        }
        await retry.click();
      }
      const row = queue.locator('li[data-state=unknown]');
      await expect(row).toHaveCount(1);
      await expect(row).toContainText('512x512');
      await expect(decision).toBeVisible();
      await expect(action('retry-step')).toHaveCount(0);
      await expect(action('remove')).toHaveCount(0);
      await expect(users).toHaveCount(imageRecovery === 'claim' ? 0 : 1);
      await expect(retry).toHaveCount(0);
      await expect(chat.locator('[data-role=send]')).toBeDisabled();
      if (imageRecovery !== 'claim') await expect(users).toHaveAttribute('data-id', /^image-result-/);
      for (const width of [760,320]) for (const theme of ['light','dark'] as const) {
        await page.setViewportSize({width:width === 320 ? 320 : 1310, height:880});
        await page.emulateMedia({colorScheme:theme});
        await expect(chat.locator('html')).toHaveAttribute('lang', language);
        await expect(chat.locator('html')).toHaveAttribute('data-theme', theme);
        await expect.poll(() => chat.locator('[data-chat-view]').evaluate(el=>el.clientWidth)).toBe(width);
        await row.hover();
        await decision.hover();
        await expect(decision).toHaveAccessibleName(/.+/);
        await expect(decision).toBeInViewport({ratio:1});
        const overflow = await chat.locator('html,[data-chat-view],.task-queue,.task-queue__bar,.task-queue__actions,.task-queue li')
          .evaluateAll(els=>Math.max(...els.map(el=>el.scrollWidth-el.clientWidth)));
        expect(overflow).toBeLessThanOrEqual(1);
        expect(await row.evaluate(el => {
          const css = getComputedStyle(el);
          return [css.fontSize, css.borderTopWidth, css.paddingTop, css.alignItems];
        })).toEqual(['12px','0px','0px','flex-start']);
        await expect(input).toHaveValue(draft);
        if ((language === 'zh-cn' && theme === 'dark' && width === 760) ||
            (language === 'de' && theme === 'light' && width === 320)) {
          await queue.screenshot({path:info.outputPath(`review-${width}.png`)});
        }
      }
      expect((await writes()).map(c=>c.command)).toEqual(expected);
      await decision.focus(); await decision.press('Enter');
      await expect(queue.locator('li')).toHaveCount(0);
      await expect(input).toBeEditable(); await expect(input).toHaveValue(draft);
      await expect(chat.locator('[data-role=send]')).toBeEnabled();
      await expect(users).toHaveCount(imageRecovery === 'claim' ? 0 : 1);
      const actions = await writes();
      expect(actions.map(c=>c.command)).toEqual([...expected,'change_queue']);
      expect(actions.at(-1)).toMatchObject({target:{generation:needsRetry ? 10 : 9},change:{action:'review',version:3,keepPaused:false}});
      expect(await original?.evaluate(node=>node.isConnected)).toBe(true);
      await send('ordinary');
      await expect.poll(async () => (await writes()).map(c=>c.command)).toEqual([
        ...expected,'change_queue','submit_execution','watch_execution',
      ]);
      expect(errors).toEqual([]);
    });
  }
}
