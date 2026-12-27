import { expect, test, type Page } from '@playwright/test';
import { project } from './dockPanel';
import { riverPng } from './riverPng';

/** Put media files into the listing. The native scheme is replaced by a route. */
async function withMedia(page: Page) {
  const panel = await project(page);
  const picture = Buffer.from((await riverPng(page)).split(',')[1]!, 'base64');
  const requests: string[] = [];
  await page.route('**/zcfile/**', route => {
    const url = new URL(route.request().url()), name = decodeURIComponent(url.pathname);
    requests.push(name.slice(name.lastIndexOf('/') + 1) + url.search);
    if (/broken|film/.test(name)) return route.fulfill({ status: 404, body: '' });
    if (name.endsWith('.pdf')) return route.fulfill({ contentType: 'text/html', body: 'PDF' });
    return route.fulfill({ contentType: 'image/png', body: picture });
  });
  await page.evaluate(() => {
    const { folders } = Reflect.get(window, 'dockTest');
    folders.docs = ['大图 #1 100%.PNG', 'broken.png', 'film.mp4', 'paper.pdf', 'logo.svg'].map(name => [name, false]);
  });
  await panel.row('docs').click();
  return { ...panel, requests, open: async (name: string) => {
    await panel.tools.getByRole('tab', { name: '文件目录', exact: true }).click();
    await panel.row(name).click();
    await expect(panel.tab(name)).toHaveAttribute('aria-selected', 'true');
  } };
}

test('Pictures fit the panel, switch to their actual size and are not read as text', async ({ page }, info) => {
  const { errors, tools, calls, open, requests } = await withMedia(page);
  await open('大图 #1 100%.PNG');
  const image = tools.locator('.media-stage img:visible'), stage = tools.locator('.media-stage:visible');
  await expect.poll(() => image.evaluate((node: HTMLImageElement) => node.naturalWidth)).toBe(900);
  const box = (await image.boundingBox())!, room = (await stage.boundingBox())!;
  expect(box.width).toBeLessThanOrEqual(room.width);
  expect(Math.abs(box.width / box.height - 1.5)).toBeLessThan(.02);
  if (info.project.name === 'chromium') for (const colorScheme of ['light', 'dark'] as const) {
    await page.emulateMedia({ colorScheme });
    await page.screenshot({ path: info.outputPath(`image-${colorScheme}.png`) });
  }
  const actual = tools.getByRole('button', { name: '原始大小', exact: true });
  await actual.click();
  await expect(actual).toHaveAttribute('aria-pressed', 'true');
  expect((await image.boundingBox())!.width).toBe(900);
  expect(await stage.evaluate(node => { node.scrollLeft = 9999; return node.scrollLeft + node.clientWidth - node.scrollWidth; })).toBe(0);
  expect(await page.evaluate(() => document.documentElement.scrollWidth - innerWidth)).toBeLessThanOrEqual(0);
  await stage.dblclick();
  await expect(actual).toHaveAttribute('aria-pressed', 'false');
  expect(await calls('read_file')).toEqual([]);
  expect((await calls('media_version'))[0].path).toBe('docs/大图 #1 100%.PNG');

  // The same file is not loaded again by a refresh. A changed one is.
  const refresh = tools.getByRole('button', { name: '刷新', exact: true });
  const count = requests.length, asked = (await calls('media_version')).length;
  await refresh.click();
  await expect.poll(async () => (await calls('media_version')).length).toBeGreaterThan(asked);
  await page.waitForTimeout(100);
  expect(requests.length).toBe(count);
  await page.evaluate(() => { Reflect.get(window, 'dockTest').mediaTag = 'v2'; });
  await refresh.click();
  await expect.poll(() => requests.at(-1)).toBe('大图 #1 100%.PNG?v=v2');
  expect(errors).toEqual([]);
});

test('PDF files, videos and drawings open in their own view, and failures are explained', async ({ page }, info) => {
  const { errors, tools, calls, open } = await withMedia(page);
  await open('paper.pdf');
  const pdf = tools.locator('iframe.media-pdf');
  await expect(pdf).toHaveAttribute('src', /docs%2Fpaper\.pdf\?v=v1$/);
  const box = (await pdf.boundingBox())!, panel = (await tools.boundingBox())!;
  expect(box.height).toBeGreaterThan(650);
  expect(box.x + box.width).toBeLessThanOrEqual(panel.x + panel.width);

  for (const name of ['broken.png', 'film.mp4']) {
    await open(name);
    await expect(tools.locator('.source-view:visible [role=alert]')).toHaveText('无法显示此文件，可能已损坏或系统不支持该格式。');
  }
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('failed.png') });
  expect(await calls('read_file')).toEqual([]);

  // A drawing is a picture first. Its source is one click away, as for a web page.
  await open('logo.svg');
  await expect(tools.locator('.media-stage img:visible')).toBeVisible();
  await tools.getByRole('button', { name: '查看源码', exact: true }).click();
  await expect(tools.locator('.source-text:visible')).toContainText('docs/logo.svg 1');
  await expect(tools.getByRole('button', { name: '原始大小', exact: true })).toHaveCount(0);

  await page.evaluate(() => { Reflect.get(window, 'dockTest').mediaTag = ''; });
  await tools.getByRole('button', { name: '查看源码', exact: true }).click();
  await expect(tools.locator('.source-view:visible [role=alert]')).toHaveText('项目或文件不可用，请检查目录权限后刷新。');
  expect(errors).toEqual([]);
});
