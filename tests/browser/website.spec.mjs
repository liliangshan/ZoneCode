import { join } from 'node:path';
import { pathToFileURL } from 'node:url';
import { expect, test } from '@playwright/test';
import { createSandbox } from '../fixtures/sandbox.mjs';

test('offline site retains the note across mobile disclosure and desktop navigation', async ({ page }) => {
  const box = await createSandbox();
  try {
    const nonLocal = [];
    await page.route(/^https?:/, route => {
      nonLocal.push(route.request().url());
      return route.abort();
    });
    await page.setViewportSize({ width: 320, height: 640 });
    await page.goto(pathToFileURL(join(box.projects[0], 'index.html')).href);
    const menu = page.getByRole('button', { name: 'Menu' });
    const nav = page.getByRole('navigation');
    const note = page.getByLabel('Trip note');
    const marker = `same-page-${Date.now()}`;
    await note.fill(marker);
    await expect(nav).toBeHidden();
    await menu.hover();
    await menu.click();
    await expect(menu).toHaveAttribute('aria-expanded', 'true');
    await expect(nav).toBeVisible();
    await nav.getByRole('link').last().evaluate(link => { link.textContent = 'LongNavigationLabel'.repeat(5); });
    expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(320);
    await page.keyboard.press('Escape');
    await expect(nav).toBeHidden();
    await expect(menu).toBeFocused();
    await menu.press('Enter');
    await nav.getByRole('link', { name: 'Trails' }).click();
    await expect(page).toHaveURL(/#trails$/);
    await expect(nav).toBeHidden();
    await page.setViewportSize({ width: 1040, height: 720 });
    await expect(menu).toBeHidden();
    await expect(nav).toBeVisible();
    await expect(note).toHaveValue(marker);
    expect(nonLocal).toEqual([]);
  } finally {
    await page.close();
    await box.dispose();
  }
});
