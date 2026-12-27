import { expect, test } from '@playwright/test';
import { project } from './dockPanel';

const guide = `---
title: 河畔步道
---
# 周末步道

先看[装备清单](#装备清单)，再读[出发计划](../docs/plan.md#route)或[外部网站](https://example.invalid/walk)。\`npm run build\` 与 **加粗**、*强调*、~~删除~~ &amp; &copy;。

- [x] 已订车票
- [ ] 带雨衣
- 普通条目
  1. 第一段
  2. 第二段

> 雨后路滑。

| 路段 | 里程 | 说明 |
| :-- | --: | :-- |
| 北岸 | 4.2 | ${'很长的说明文字'.repeat(12)} |

\`\`\`ts
const route = '${'river-'.repeat(30)}'; // <b>text</b>
\`\`\`

<p align="center"><img src="https://example.invalid/logo.png" alt="标志" onerror="window.hacked = 1"><br><b onclick="window.hacked = 2">居中文字</b></p>
<script>window.hacked = 3</script>

[脚本](javascript:window.hacked=4) ![地图](https://example.invalid/map.png) [越界](../../secret.md)

${'一段较长的正文。'.repeat(120)}

## 装备清单

${'unbroken'.repeat(40)}
`;

/** Put the documents into the double before the file list opens their folder. */
async function open(page: Parameters<typeof project>[0]) {
  const requests: string[] = [];
  page.on('request', r => { if (r.url().includes('example.invalid')) requests.push(r.url()); });
  const desktop = await project(page);
  await page.evaluate(guide => {
    const { folders, texts } = Reflect.get(window, 'dockTest');
    folders[''].push(['site', true]);
    folders.site = [['guide.md', false], ['index.html', false], ['other.html', false], ['broken.html', false]];
    texts['site/guide.md'] = guide;
    texts['site/broken.html'] = texts['site/index.html'] = '<h1>River walks</h1>';
  }, guide);
  await desktop.tools.getByRole('button', { name: '刷新', exact: true }).click();
  await desktop.row('site').click();
  return { ...desktop, requests, view: desktop.tools.locator('.source-view:visible') };
}

test('Documents: Markdown opens formatted, stays inert, and shows its source on request', async ({ page }, info) => {
  const { tools, row, tab, view, errors, requests, draft } = await open(page);
  await draft.fill('保留草稿');
  await row('guide.md').click();
  const doc = view.locator('.md-view');
  await expect(doc.locator('h1')).toHaveText('周末步道');
  await expect(doc.locator('pre').first()).toHaveText('title: 河畔步道');
  await expect(doc.locator('p').first()).toContainText('& ©');
  await expect(doc.locator('strong')).toHaveText('加粗');
  await expect(doc.locator('li[data-task] input')).toHaveCount(2);
  await expect(doc.locator('li ol li')).toHaveText(['第一段', '第二段']);
  await expect(doc.locator('td').nth(1)).toHaveCSS('text-align', 'right');
  await expect(doc.locator('pre').last()).toContainText('<b>text</b>');
  await expect(doc.locator('.md-html b')).toHaveText('居中文字');
  await expect(doc.locator('img, script, a, [onclick], [onerror]')).toHaveCount(0);
  await expect(doc.locator('.md-image')).toHaveText(['标志', '地图']);
  await expect(doc.getByRole('link')).toHaveText(['装备清单', '出发计划']);
  // Wide tables and code scroll by themselves.
  expect(await doc.evaluate(el => el.scrollWidth - el.clientWidth)).toBeLessThanOrEqual(1);
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('markdown.png') });
  if (info.project.name === 'chromium') {
    await page.emulateMedia({ colorScheme: 'dark' });
    await page.screenshot({ path: info.outputPath('markdown-dark.png') });
  }
  await doc.getByRole('link', { name: '装备清单' }).click();
  await expect(doc.locator('h2')).toBeInViewport();
  const button = view.getByRole('button', { name: '查看源码', exact: true });
  await expect(button).toHaveAttribute('aria-pressed', 'false');
  await expect(view.getByRole('button', { name: '自动换行' })).toHaveCount(0);
  await button.click();
  await expect(view.locator('.source-text pre')).toContainText('# 周末步道');
  await expect(view.getByRole('button', { name: '自动换行' })).toHaveAttribute('aria-pressed', 'true');
  await button.click();
  await doc.getByRole('link', { name: '出发计划' }).focus(); await page.keyboard.press('Enter');
  await expect(tab('plan.md')).toHaveAttribute('aria-selected', 'true');
  await expect(view.locator('.md-view')).toContainText('docs/plan.md 1');
  await expect(tools.locator('[role=alert]:visible')).toHaveCount(0);
  await expect(draft).toHaveValue('保留草稿');
  expect(await page.evaluate(() => Reflect.get(window, 'hacked'))).toBeUndefined();
  expect(requests).toEqual([]); expect(errors).toEqual([]);
});

test('Documents: HTML opens in the isolated view, which follows the tab on screen', async ({ page }, info) => {
  const { tools, row, tab, view, calls, errors } = await open(page);
  const actions = async () => (await calls('preview_action')).map(c => ({ ...c.action, session: c.scope.sessionId }));
  const last = async () => { const { kind, path } = (await actions()).at(-1)!; return path ? `${kind} ${path}` : kind; };
  await row('index.html').click();
  await expect.poll(last).toBe('open site/index.html');
  await expect(view.locator('.preview-slot')).toHaveAttribute('aria-busy', 'false');
  // The page gets exactly the space below the toolbar.
  const box = (await view.locator('.preview-slot').boundingBox())!, { bounds } = (await actions()).at(-1)!;
  for (const key of ['x', 'y', 'width', 'height'] as const) expect(Math.abs(bounds[key] - box[key])).toBeLessThanOrEqual(1);
  expect(box.height).toBeGreaterThan(600);
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('html.png') });
  // A menu would open below the page, so the page makes room.
  await tab('index.html').click({ button: 'right' }); await expect.poll(last).toBe('hide');
  await page.keyboard.press('Escape'); await expect.poll(last).toBe('layout');
  await view.getByRole('button', { name: '刷新', exact: true }).click(); await expect.poll(last).toMatch('reload');
  await tab('文件目录').click(); await expect.poll(last).toBe('hide');
  await row('other.html').click(); await expect.poll(last).toBe('open site/other.html');
  // The other page has the surface now, so this one opens again.
  await tab('index.html').click(); await expect.poll(last).toBe('open site/index.html');
  await view.getByRole('button', { name: '查看源码', exact: true }).click(); await expect.poll(last).toBe('close');
  await expect(view.locator('.source-text')).toContainText('<h1>River walks</h1>');
  await tab('文件目录').click(); await row('broken.html').click();
  await expect(view.getByRole('alert')).toHaveText('无法预览此网页，已显示源码。');
  await expect(view.locator('.source-text')).toContainText('<h1>River walks</h1>');
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('broken.png') });
  await expect(tools.locator('iframe')).toHaveCount(0); expect(errors).toEqual([]);
});

test('Documents: closing a second HTML file returns the surface to the first file', async ({ page }) => {
  const { tools, row, tab, calls, errors } = await open(page);
  const last = async () => { const { action } = (await calls('preview_action')).at(-1)!; return action.path ? `${action.kind} ${action.path}` : action.kind; };
  await expect(tools.locator('.dock-quick-tools')).not.toContainText('浏览器');
  await row('index.html').click(); await expect.poll(last).toBe('open site/index.html');
  await tab('文件目录').click(); await row('other.html').click(); await expect.poll(last).toBe('open site/other.html');
  await tools.getByRole('button', {name:'关闭标签 · other.html'}).click();
  await expect(tab('index.html')).toHaveAttribute('aria-selected','true'); await expect.poll(last).toBe('open site/index.html');
  await expect(tools.locator('.source-view:visible .preview-slot')).toHaveAttribute('aria-busy', 'false');
  await expect(tools.getByRole('alert')).toHaveCount(0); expect(errors).toEqual([]);
});
