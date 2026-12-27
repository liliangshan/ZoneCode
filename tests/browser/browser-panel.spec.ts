import { chromium, expect, test as base, type Page } from '@playwright/test';
import { execFileSync, spawn } from 'node:child_process';
import { chmod, mkdtemp, readdir, readFile, realpath, rm, writeFile } from 'node:fs/promises';
import { createServer } from 'node:http';
import type { AddressInfo } from 'node:net';
import { createRequire } from 'node:module';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { createInterface } from 'node:readline';
import { enqueue, pageAddress, pageKey, type PageEvent } from '../../src/shell/browserInput';
import { widen } from './dockPanel';

const site = (path: string) => `<!doctype html><meta charset="utf-8"><title>${path === '/' ? '河畔笔记' : `第二页 ${'很长的标题'.repeat(12)}`}</title>
<style>body{margin:0;padding:24px;font:16px sans-serif;background:#f3f7f1;color:#223}input,select,button,a{display:block;margin:0 0 14px;width:260px;height:32px;box-sizing:border-box}</style>
<h1>周末路线</h1><input id="note" placeholder="备注"><select id="pick"><option>河边</option><option>山顶</option><option disabled>封路</option><option>湖畔</option></select>
<button id="go" onclick="document.title='已点击 '+note.value+' '+pick.value;console.error('fixture '+note.value)">保存</button>
<a href="/two" target="_blank">新窗口</a><p style="height:2400px">长页面</p><script>/* source marker */</script>`;

const files = `<!doctype html><meta charset="utf-8"><title>文件</title><style>body{margin:0;padding:24px;background:#f3f7f1}input,button,a{display:block;margin:0 0 14px;width:260px;height:32px}</style>
<input id="field" type="file" multiple onchange="document.title=[...this.files].map(f=>f.name).join('+')"><button id="ask" onclick="field.click()">上传</button>
<a id="get" href="/report">报告</a><a id="slow" href="/slow">慢</a>`;

/** Says what the server and the page know about the device. The embedded page belongs to another site. */
const phone = (url: string, agent: string, host: string) => `<!doctype html><meta charset="utf-8">${url.includes('wide') ? '' : '<meta name="viewport" content="width=device-width">'}<title>${url}</title>
<style>body{margin:0;background:#f3f7f1;font:16px sans-serif}button,select,a{display:block;margin:12px;width:200px;height:40px}@media(max-width:500px){h1{color:#a33}}</style>
<h1 id="agent">${/iPhone|Android|iPad/.exec(agent)?.[0] ?? 'computer'}</h1><button id="tap">点这里</button><select id="pick"><option>河边</option><option>山顶</option></select><a id="new" href="/phone?new" target="_blank">新窗口</a>
<script>window.log=[];for(const n of ['touchstart','click','mousemove'])tap.addEventListener(n,()=>log.push(n))</script>
${url === '/phone' ? `<iframe src="http://localhost:${host.split(':')[1]}/phone?inner" style="border:0;height:90px"></iframe>` : ''}<p style="height:2400px">长页面</p>`;

type Ask = (method: string, params: object) => Promise<any>;
/** The shell runs in the browser under test. The host script and its Chromium are the ones of the app. Only Rust is replaced. */
const test = base.extend<{ home: string; ask: Ask; address: string }>({
  home: async ({}, use) => {
    const home = await realpath(await mkdtemp(join(tmpdir(), 'zone-browser-')));
    await use(home);
    await rm(home, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
  },
  address: async ({}, use) => {
    const server = createServer((req, res) => {
      if (req.url === '/report') { res.setHeader('content-disposition', `attachment; filename*=UTF-8''${encodeURIComponent(`${'很长的报告名称'.repeat(9)}.txt`)}`); res.end('report'); return; }
      if (req.url === '/slow') { res.writeHead(200, { 'content-disposition': 'attachment; filename="slow.bin"', 'content-length': 4000000 }); res.write(Buffer.alloc(1000000)); return; }
      if (req.url!.startsWith('/phone')) { res.setHeader('content-type', 'text/html'); res.end(phone(req.url!, req.headers['user-agent']!, req.headers.host!)); return; }
      res.setHeader('content-type', 'text/html'); res.end(req.url === '/files' ? files : site(req.url!));
    });
    await new Promise<void>(done => server.listen(0, '127.0.0.1', done));
    await use(`http://127.0.0.1:${(server.address() as AddressInfo).port}/`);
    server.closeAllConnections(); server.close();
  },
  ask: async ({ home }, use) => {
    const core = createRequire(import.meta.url).resolve('playwright-core');
    const child = spawn(process.execPath, ['-e', await readFile('src-tauri/src/browser_tool/host.cjs', 'utf8'), '--', core, chromium.executablePath(), join(home, 'profiles'), join(home, 'downloads')], { stdio: ['pipe', 'pipe', 'inherit'] });
    const waiting = new Map<number, [(v: any) => void, (e: any) => void]>();
    let id = 0;
    createInterface({ input: child.stdout }).on('line', row => {
      const { id, result, error } = JSON.parse(row), [yes, no] = waiting.get(id)!;
      waiting.delete(id);
      if (error) no(Error(`page:${error.message}`)); else yes(result);
    });
    await use((method, params) => new Promise((yes, no) => { waiting.set(++id, [yes, no]); child.stdin.write(`${JSON.stringify({ jsonrpc: '2.0', id, method, params })}\n`); }));
    const ended = new Promise(done => child.once('exit', done));
    child.stdin.end(); await ended;
  },
});

async function shell(page: Page, ask: Ask, size = { width: 1460, height: 850 }) {
  const errors: string[] = [];
  page.on('pageerror', e => errors.push(e.message));
  await page.exposeFunction('askHost', async (method: string, params: object) => {
    try { return { value: await ask(method, params) }; } catch (e) { return { error: (e as Error).message }; }
  });
  await page.addInitScript(() => {
    if (window !== top) return;
    const ids = ['11111111-1111-4111-8111-111111111111', '22222222-2222-4222-8222-222222222222'];
    let channel: any;
    const copies: string[] = [], native: object[] = [];
    Object.defineProperty(navigator, 'clipboard', { value: { write: async (rows: any[]) => { for (const row of rows) for (const type of row.types) copies.push(type === 'text/plain' ? await (await row.getType(type)).text() : `${type}:${(await row.getType(type)).size > 1000}`); } } });
    Object.assign(window, { isTauri: true, copies, native, modelOpened: (projectId: string, chatArea: string) => channel.onmessage({ projectId, chatArea }), __TAURI_INTERNALS__: {
      transformCallback: () => 1, unregisterCallback: () => {},
      async invoke(command: string, args: any) {
        if (command === 'list_projects') return { setup: { finished: true }, systemEvents: true, projects: ids.map((projectId, i) => ({ projectId, state: 'open', displayName: i ? '山间网站' : '河畔网站', path: `/demo/${i}/site` })) };
        if (command === 'load_preferences' || command === 'watch_system') return null;
        if (command === 'watch_browser') { channel = args.channel; return null; }
        if (command === 'list_providers' || command === 'runtime_states') return [];
        if (command === 'load_area') return { ...args, state: 'open', messages: [], draft: { text: '', attachments: [] }, queue: { queueId: crypto.randomUUID(), version: 1, paused: null, items: [] } };
        if (/^browser_(choose_files|show_download)$/.test(command)) native.push({ command, chooser: args.chooser, kind: args.kind, download: args.download });
        if (command === 'browser_show_download') return null;
        if (command !== 'browser_action' && command !== 'browser_choose_files') throw 'unexpected';
        const { kind, ...rest } = command === 'browser_action' ? args.action : { kind: 'attach', chooser: args.chooser, paths: [Reflect.get(window, 'picked')] };
        const answer = await (window as any).askHost(kind, { ...rest, project: args.projectId, area: args.chatArea });
        if (answer.error) throw answer.error;
        return answer.value;
      },
    } });
  });
  await page.setViewportSize(size);
  await page.goto('/');
  const panel = page.locator('.browser-panel');
  const button = (name: string) => panel.getByRole('button', { name, exact: true });
  /** The canvas is dark, light or empty where the page is. */
  const pixel = (x: number, y: number) => panel.locator('canvas').evaluate((c: HTMLCanvasElement, [x, y]) => [...c.getContext('2d')!.getImageData(x * 2, y * 2, 1, 1).data], [x, y] as const);
  const shot = (name: string) => page.screenshot({ path: test.info().outputPath(`${name}.png`) });
  return { panel, button, pixel, shot, errors };
}
/** JPEG may be off by a little. */
const painted = async (pixel: (x: number, y: number) => Promise<number[]>) => (await pixel(5, 5)).every((v, i) => Math.abs(v - [243, 247, 241, 255][i]!) < 4);
const project = { project: '11111111-1111-4111-8111-111111111111', area: 'main' };

test('Browser panel: one page for the user and the model, with content, source, console and screenshot', async ({ page, ask, address }) => {
  const { panel, button, pixel, shot, errors } = await shell(page, ask);
  await page.locator('[data-area=main]').first().click();
  await page.evaluate(id => Reflect.get(window, 'modelOpened')(id, 'main'), project.project);
  await expect(panel).toContainText('同一个页面');
  await shot('empty');
  await panel.getByRole('textbox', { name: '网页地址' }).fill(address.slice(7));
  await button('打开网页').click();
  await expect(button('控制台')).toBeVisible();
  await expect.poll(() => painted(pixel)).toBe(true);
  await widen(page);
  await expect.poll(async () => (await panel.locator('.browser-slot').boundingBox())!.width).toBeGreaterThan(640);

  // Mouse, keyboard, input method and a list of the system.
  const field = panel.getByRole('textbox', { name: '网页', exact: true });
  await expect.poll(async () => { // the size of the page follows the panel
    const slot = (await panel.locator('.browser-slot').boundingBox())!;
    return Math.abs((await ask('tool', { ...project, name: 'browser_eval', args: { script: 'innerWidth' } }).then(r => Number(/\d+/.exec(JSON.stringify(r))![0]))) - slot.width);
  }).toBeLessThan(2);
  const at = async (selector: string) => {
    const r = await ask('tool', { ...project, name: 'browser_eval', args: { script: `(() => { const r = document.querySelector('${selector}').getBoundingClientRect(); return Math.round(r.x + 20) + ',' + Math.round(r.y + 10); })()` } });
    const [, x, y] = /(\d+),(\d+)/.exec(JSON.stringify(r))!;
    return { x: Number(x), y: Number(y) };
  };
  await field.click({ position: await at('#note') });
  await page.keyboard.type('ab c');
  await page.keyboard.press('Backspace');
  await page.keyboard.insertText('河');
  await field.click({ position: await at('#pick') });
  const list = panel.getByRole('listbox');
  await expect(list.getByRole('option')).toHaveText(['河边', '山顶', '封路', '湖畔']);
  await expect(list.getByRole('option', { name: '封路' })).toBeDisabled();
  await list.getByRole('option', { name: '湖畔' }).hover();
  await shot('list');
  await list.getByRole('option', { name: '湖畔' }).click();
  await expect(list).toHaveCount(0);
  await field.click({ position: await at('#go') });
  await expect(panel.locator('.browser-tab')).toContainText('已点击 ab 河 湖畔');
  await field.hover(); await page.mouse.wheel(0, 300);
  await expect.poll(() => ask('tool', { ...project, name: 'browser_eval', args: { script: 'scrollY > 200' } }).then(JSON.stringify)).toContain('true');
  await shot('page');

  await button('页面内容').click(); await expect(panel.locator('pre')).toContainText('周末路线');
  await button('复制').click(); await expect(button('已复制')).toBeVisible();
  await button('页面源码').click(); await expect(panel.locator('pre')).toContainText('/* source marker */');
  await expect(panel.locator('pre script')).toHaveCount(0);
  await shot('source');
  await button('控制台 (1)').click(); await expect(panel.locator('pre')).toContainText('fixture ab 河');
  await button('截图').click(); await expect(panel.locator('.browser-shot img')).toBeVisible();
  expect(await panel.locator('.browser-shot img').evaluate((e: HTMLImageElement) => e.naturalWidth)).toBeGreaterThan(640);
  await expect(panel.locator('.browser-slot')).toBeHidden();
  await shot('screenshot');
  await panel.locator('.browser-shot').getByRole('button', { name: '复制', exact: true }).click();
  await expect.poll(() => page.evaluate(() => Reflect.get(window, 'copies'))).toEqual([expect.stringContaining('周末路线'), 'image/png:true']);
  await button('关闭截图').click(); await expect(panel.locator('.browser-slot')).toBeVisible();

  // The panel shows the picture of an idle page again after it was closed.
  await page.getByRole('button', { name: '收起右栏' }).click(); await expect(panel).toBeHidden();
  await page.getByRole('button', { name: '聊天菜单' }).click();
  await page.getByRole('button', { name: '项目工具', exact: true }).click();
  await expect.poll(() => painted(pixel)).toBe(true);

  // Only the area that owns the page shows it.
  await page.locator('[data-area=parallel]').first().click();
  await expect(panel).toContainText('同一个页面');
  await page.locator('[data-area=main]').first().click();
  await expect(panel.locator('.browser-tab')).toHaveCount(1);
  await panel.getByRole('textbox', { name: '网页地址' }).fill('file:///etc/hosts'); await button('打开网页').click();
  await expect(panel.getByRole('alert')).toHaveText('只能打开完整的 http 或 https 地址。');
  await button('关闭浏览器').click();
  await expect(panel).toContainText('同一个页面');
  expect(errors).toEqual([]);
});

test('Browser panel: the model opens it on the right, also in dark and narrow windows', async ({ page, ask, address }) => {
  await page.emulateMedia({ colorScheme: 'dark' });
  const { panel, button, pixel, shot, errors } = await shell(page, ask);
  await page.locator('[data-area=main]').first().click();
  await expect(panel).toHaveCount(0);
  await ask('tool', { ...project, name: 'browser_open', args: { url: `${address}two?${'path='.repeat(60)}` } });
  // A page of another area leaves this one alone.
  await page.evaluate(id => Reflect.get(window, 'modelOpened')(id, 'parallel'), project.project);
  await expect(panel).toHaveCount(0);
  await page.evaluate(id => Reflect.get(window, 'modelOpened')(id, 'main'), project.project);
  await expect(panel.locator('.browser-tab')).toHaveCount(1);
  await ask('tool', { ...project, name: 'browser_open', args: { url: address, forceNew: true } });
  await expect(panel.locator('.browser-tab')).toHaveCount(2);
  await expect.poll(() => painted(pixel)).toBe(true);
  await panel.locator('.browser-tab').first().hover();
  await shot('dark');
  await panel.locator('.browser-tab button').first().click();
  await expect(panel.locator('.browser-tab').first()).toHaveAttribute('data-current', 'true');
  await page.setViewportSize({ width: 320, height: 720 });
  await page.getByRole('button', { name: '聊天菜单' }).click();
  await page.getByRole('button', { name: '项目工具', exact: true }).click();
  await expect(panel).toBeVisible();
  await expect.poll(() => panel.evaluate(e => e.scrollWidth - e.clientWidth)).toBeLessThanOrEqual(1);
  await expect.poll(async () => (await panel.locator('.browser-slot').boundingBox())!.height).toBeGreaterThan(200);
  await expect(button('截图')).toBeInViewport();
  await page.waitForTimeout(1500);
  await shot('narrow');
  await button('页面源码').click(); await expect(panel.locator('pre')).toContainText('周末路线');
  await shot('narrow-source');
  expect(errors).toEqual([]);
});

test('Browser panel: files go to the page and downloads are kept', async ({ page, ask, address, home }) => {
  const { panel, button, shot, errors } = await shell(page, ask);
  const own = join(home, 'own.txt'), extra = join(home, 'extra.txt');
  await writeFile(own, 'own'); await writeFile(extra, 'extra');
  await page.evaluate(path => Reflect.set(window, 'picked', path), own);
  const tool = async (name: string, args: object) => (await ask('tool', { ...project, name, args })).content[0].text as string;
  const native = () => page.evaluate(() => Reflect.get(window, 'native') as { command: string; kind?: string; download?: string }[]);
  await page.locator('[data-area=main]').first().click();
  await page.evaluate(id => Reflect.get(window, 'modelOpened')(id, 'main'), project.project);
  await panel.getByRole('textbox', { name: '网页地址' }).fill(`${address}files`);
  await button('打开网页').click();
  const tab = panel.locator('.browser-tab');
  await expect(tab).toContainText('文件');
  await page.waitForTimeout(500);

  // The click of the user opens the window of the system without another step.
  const spot = JSON.parse(await tool('browser_eval', { script: '(r => [Math.round(r.x + 20), Math.round(r.y + 10)])(ask.getBoundingClientRect())' }));
  await panel.getByRole('textbox', { name: '网页', exact: true }).click({ position: { x: spot[0], y: spot[1] } });
  await expect(tab).toContainText('own.txt');
  expect(await native()).toMatchObject([{ command: 'browser_choose_files', kind: 'files' }]);
  await expect(panel.getByText('网页需要您选择文件。')).toHaveCount(0);

  // The model gets the question itself. The user may answer instead, or refuse.
  expect(await tool('browser_act', { action: 'click', selector: '#ask' })).toContain('browser_upload');
  await expect(panel.getByText('网页需要您选择文件。')).toBeVisible();
  await shot('asks');
  await panel.getByRole('status').getByRole('button', { name: '取消' }).click();
  await expect(panel.getByText('网页需要您选择文件。')).toHaveCount(0);
  expect(await native()).toHaveLength(1);
  for (const args of [{}, { selector: '#ask' }, { selector: '#field' }]) {
    await tool('browser_eval', { script: 'field.value = document.title = ""' });
    await tool('browser_upload', { ...args, paths: [own, extra] });
    expect(await tool('browser_eval', { script: 'document.title' })).toContain('own.txt+extra.txt');
  }
  await tool('browser_act', { action: 'click', selector: '#ask' });
  expect(await tool('browser_upload', { paths: [extra] })).toContain('Title: extra.txt');
  await expect(panel.getByText('网页需要您选择文件。')).toHaveCount(0);

  // A second file of the same name does not replace the first.
  const list = panel.getByRole('list', { name: '下载的文件' });
  for (const end of ['', ' (1)']) {
    const said = await tool('browser_act', { action: 'click', selector: '#get' });
    const path = /Downloaded: (.+)/.exec(said)![1]!;
    expect(path.startsWith(join(home, 'downloads', '很长')) && path.endsWith(`称${end}.txt`)).toBe(true);
    if (process.platform === 'darwin') expect(execFileSync('/usr/bin/xattr', ['-p', 'com.apple.quarantine', path], { encoding: 'utf8' })).toMatch(/^0081;[0-9a-f]+;ZoneCode;/);
    expect(await readFile(path, 'utf8')).toBe('report');
  }
  await expect(list.getByRole('button', { name: '在文件夹中显示' })).toHaveCount(2);
  await list.getByRole('button', { name: '在文件夹中显示' }).first().click();
  expect((await native()).at(-1)).toMatchObject({ command: 'browser_show_download', download: expect.stringMatching(/^d/) });
  expect(await tool('browser_navigate', { url: `${address}report` })).toContain('The page has not changed.');

  // The system may keep ZoneCode out of the folder.
  await chmod(join(home, 'downloads'), 0o500);
  expect(await tool('browser_act', { action: 'click', selector: '#get' })).toContain('may not write to the Downloads folder');
  await expect(list.getByText('无法写入「下载」文件夹')).toBeVisible();
  await shot('denied');
  await chmod(join(home, 'downloads'), 0o700);
  await list.getByRole('button', { name: '从列表移除' }).first().click();

  // The model hears about a long download after a while, and the user can stop it.
  const waiting = tool('browser_act', { action: 'click', selector: '#slow' });
  await expect(list.getByText('正在下载 25%')).toBeVisible();
  await shot('downloads');
  await page.setViewportSize({ width: 320, height: 720 });
  await page.getByRole('button', { name: '聊天菜单' }).click();
  await page.getByRole('button', { name: '项目工具', exact: true }).click();
  await expect(panel).toBeVisible();
  expect(await panel.evaluate(e => e.scrollWidth - e.clientWidth)).toBeLessThanOrEqual(1);
  await shot('downloads-narrow');
  await list.getByRole('button', { name: '取消下载' }).click();
  expect(await waiting).toContain('Download not completed: slow.bin');
  await expect(list.locator('li')).toHaveCount(3);
  await page.emulateMedia({ colorScheme: 'dark' });
  await shot('downloads-dark');
  expect(errors).toEqual([]);
});

test('Browser panel: every tab is a browser that shares nothing, in both areas at once', async ({ page, ask, address, home }) => {
  test.setTimeout(60000); // about ten starts of a browser
  const { panel, button, pixel, shot, errors } = await shell(page, ask);
  const run = async (area: string, name: string, args: object) => (await ask('tool', { ...project, area, name, args })).content[0].text as string;
  const mark = (value: string) => `localStorage.who = '${value}'; document.cookie = 'who=${value};max-age=999'; 0`;
  const seen = (area: string, browser: number) => run(area, 'browser_eval', { browser, script: '[localStorage.who ?? "-", document.cookie || "-"].join()' });
  // The same address four times.
  expect(await run('main', 'browser_open', { url: address })).toContain('Browser: 1\n');
  expect(await run('main', 'browser_open', { url: address, forceNew: true })).toContain('Browser: 2 (also open: 1)');
  await run('main', 'browser_open', { url: address, forceNew: true });
  await run('parallel', 'browser_open', { url: address });
  await run('main', 'browser_eval', { browser: 1, script: mark('one') });
  await run('main', 'browser_eval', { browser: 2, script: mark('two') });
  expect(await seen('main', 1)).toContain('who=one');
  expect(await seen('main', 2)).toContain('who=two');
  expect(await seen('main', 3)).toBe('"-,-"');
  expect(await seen('parallel', 1)).toBe('"-,-"');
  await run('parallel', 'browser_eval', { script: mark('parallel') });
  await expect(run('main', 'browser_get_content', { browser: 7 })).rejects.toThrow('Browser 7 is not open. Open: 1, 2, 3.');

  // A window that the page opens needs its sign-in, so it stays in the same tab. Going back closes it.
  expect(await run('main', 'browser_act', { browser: 2, action: 'click', selector: 'a' })).toContain('new page opened in this browser');
  expect(await run('main', 'browser_eval', { script: 'location.pathname + document.cookie' })).toContain('/twowho=two');
  await page.locator('[data-area=main]').first().click();
  await page.evaluate(id => Reflect.get(window, 'modelOpened')(id, 'main'), project.project);
  const tabs = panel.locator('.browser-tab');
  await expect(tabs).toHaveCount(3);
  await expect(tabs.nth(1)).toHaveAttribute('data-current', 'true');
  await expect(tabs.nth(1)).toContainText('第二页');
  await shot('popup');
  await button('后退').click();
  await expect(tabs.nth(1)).toContainText('河畔笔记');
  await expect(tabs).toHaveCount(3);
  await expect.poll(() => painted(pixel)).toBe(true);

  // The user opens one more.
  await button('新建浏览器').click();
  await expect(tabs).toHaveCount(4);
  await expect(panel.locator('.browser-slot')).toBeHidden();
  await expect(panel).toContainText('数据互不相通');
  await shot('new');
  await tabs.last().getByRole('button', { name: '取消' }).click();
  await expect(panel.locator('.browser-slot')).toBeVisible();
  await button('新建浏览器').click();
  await panel.getByRole('textbox', { name: '网页地址' }).fill(address);
  await button('打开网页').click();
  await expect(tabs.last()).toHaveAttribute('data-current', 'true');
  await expect(tabs.last()).toContainText('4');
  await expect(tabs.last()).toContainText('河畔笔记');
  expect(await seen('main', 4)).toBe('"-,-"');
  await shot('four');

  // The other area has its own browsers, and they go on when these close.
  await page.locator('[data-area=parallel]').first().click();
  await expect(tabs).toHaveCount(1);
  await expect.poll(() => painted(pixel)).toBe(true);
  await page.locator('[data-area=main]').first().click();
  await expect(tabs).toHaveCount(4);
  for (let left = 4; left--;) { await button('关闭浏览器').first().click(); await expect(tabs).toHaveCount(left); }
  expect(await seen('parallel', 1)).toContain('who=parallel');

  // Only browser 1 remembers.
  await run('main', 'browser_open', { url: address });
  await run('main', 'browser_open', { url: address, forceNew: true });
  expect(await seen('main', 1)).toContain('one,who=one');
  expect(await seen('main', 2)).toBe('"-,-"');
  expect((await readdir(join(home, 'profiles', project.project))).sort()).toEqual(['main', 'parallel']);
  await ask('release', { project: project.project });
  expect(await run('parallel', 'browser_open', { url: address })).toContain('Browser: 1\n');
  expect(await seen('parallel', 1)).toContain('who=parallel');

  await page.emulateMedia({ colorScheme: 'dark' });
  for (let n = 0; n < 6; n++) await run('main', 'browser_open', { url: `${address}two`, forceNew: true });
  await page.setViewportSize({ width: 320, height: 720 });
  await page.getByRole('button', { name: '聊天菜单' }).click();
  await page.getByRole('button', { name: '项目工具', exact: true }).click();
  await expect(tabs).toHaveCount(6);
  expect(await panel.evaluate(e => e.scrollWidth - e.clientWidth)).toBeLessThanOrEqual(1);
  await expect(tabs.last()).toBeInViewport();
  await page.waitForTimeout(800);
  await shot('many-narrow');
  expect(errors).toEqual([]);
});

test('Browser panel: a page is shown and used as on a phone, and as on a computer again', async ({ page, ask, address }) => {
  test.setTimeout(60000);
  const { panel, button, pixel, shot, errors } = await shell(page, ask);
  const run = async (name: string, args: object) => (await ask('tool', { ...project, name, args })).content[0].text as string;
  const read = async (script: string) => JSON.parse(await run('browser_eval', { script }));
  const state = () => read('({ agent: agent.textContent, width: innerWidth, screen: screen.width, touch: navigator.maxTouchPoints > 0, ratio: devicePixelRatio, mobile: navigator.userAgentData?.mobile, coarse: matchMedia("(pointer: coarse)").matches })');
  await page.locator('[data-area=main]').first().click();
  await page.evaluate(id => Reflect.get(window, 'modelOpened')(id, 'main'), project.project);
  await panel.getByRole('textbox', { name: '网页地址' }).fill(`${address}phone`);
  await button('打开网页').click();
  await expect.poll(() => painted(pixel)).toBe(true);
  const computer = await state();
  expect(computer).toMatchObject({ agent: 'computer', touch: false, ratio: 2, coarse: false });
  await run('browser_eval', { script: 'localStorage.who = "me"' });
  await shot('computer');

  // The user picks a phone. The browser stays the same one.
  const device = panel.getByRole('combobox', { name: '模拟设备' }), screen = panel.locator('.browser-screen');
  await device.click();
  await shot('devices');
  await panel.getByRole('option', { name: 'iPhone 17', exact: true }).click();
  await expect(panel.locator('.browser-device')).toContainText('402 × 681');
  await expect(device).toBeEnabled();
  expect(await state()).toEqual({ agent: 'iPhone', width: 402, screen: 402, touch: true, ratio: 3, mobile: true, coarse: true });
  expect(await read('localStorage.who')).toBe('me');
  expect(await run('browser_get_content', {})).toMatch(/Device: iPhone 17 \(402x681\)[^]*iframe[^]*heading "iPhone"/);
  await expect.poll(async () => { const r = (await screen.boundingBox())!; return Math.abs(r.width / r.height - 402 / 681); }).toBeLessThan(0.01);
  await expect.poll(() => painted(pixel)).toBe(true);
  await shot('phone');

  // The mouse is a finger, at the right place even if the picture is smaller.
  const field = panel.getByRole('textbox', { name: '网页', exact: true });
  const at = async (selector: string) => {
    const [x, y, scale] = await read(`(() => { const r = document.querySelector('${selector}').getBoundingClientRect(), v = visualViewport; return [(r.x + 20 - v.offsetLeft) * v.scale, (r.y + 10 - v.offsetTop) * v.scale, v.scale]; })()`);
    const box = (await screen.boundingBox())!, wide = Number(/^\d+/.exec((await panel.locator('.browser-device > span').textContent())!)![0]);
    expect(scale).toBeGreaterThan(0);
    return { x: x * box.width / wide, y: y * box.width / wide };
  };
  const tapped = async () => { await field.hover({ position: await at('#tap') }); await field.click({ position: await at('#tap') }); };
  await tapped();
  await expect.poll(() => read('log.filter(n => n !== "mousemove").join()')).toBe('touchstart,click');
  await run('browser_eval', { script: 'log.length = 0' });
  await run('browser_act', { action: 'click', selector: '#tap' });
  expect(await read('log.filter(n => n !== "mousemove").join()')).toBe('touchstart,click');
  await field.click({ position: await at('#pick') });
  const list = panel.getByRole('listbox', { name: '' });
  await expect(list.getByRole('option')).toHaveText(['河边', '山顶']);
  await shot('phone-list');
  await list.getByRole('option', { name: '山顶' }).click();
  expect(await read('pick.value')).toBe('山顶');
  // A quick swipe never turns back, even if the panel was busy when it began.
  const box = (await screen.boundingBox())!;
  await page.mouse.move(box.x + 150, box.y + box.height * .8); await page.mouse.down();
  for (let n = 1; n <= 8; n++) { await page.waitForTimeout(8); await page.mouse.move(box.x + 150, box.y + box.height * (.8 - n * .06)); }
  await page.mouse.up();
  await expect.poll(() => read('scrollY')).toBeGreaterThan(100);
  await page.waitForTimeout(1500);
  expect(await read('scrollY')).toBeGreaterThan(250); // the way of the finger, and more if it did not stop first
  await run('browser_eval', { script: 'scrollTo(0, 0)' });
  await field.hover(); await page.mouse.wheel(0, 300);
  await expect.poll(() => read('scrollY')).toBeGreaterThan(100);

  // On its side without a reload, and in windows that the page opens.
  await page.waitForTimeout(400); // the wheel runs out
  await run('browser_eval', { script: 'window.kept = 1; scrollTo(0, 0)' });
  await button('横屏').click();
  await expect(button('横屏')).toHaveAttribute('aria-pressed', 'true');
  await expect(button('横屏')).toBeEnabled();
  expect(await read('[window.kept, innerWidth > innerHeight, screen.width > screen.height, screen.orientation.type]')).toEqual([1, true, true, 'landscape-primary']);
  await expect.poll(async () => { const r = (await screen.boundingBox())!; return r.width > r.height; }).toBe(true);
  await page.waitForTimeout(500);
  await shot('landscape');
  await button('横屏').click();
  await expect(panel.locator('.browser-device')).toContainText('402 × 681');
  await run('browser_act', { action: 'click', selector: '#new' });
  expect(await state()).toMatchObject({ agent: 'iPhone', width: 402, touch: true });
  await button('后退').click();
  // The page behind a closed window comes back in its own proportions.
  await page.waitForTimeout(600);
  expect(await panel.locator('canvas').evaluate((c: HTMLCanvasElement) => c.width / c.height)).toBeCloseTo(402 / 681, 2);

  // A page that is not made for phones is shown at a smaller scale. Taps still arrive.
  await run('browser_navigate', { url: `${address}phone?wide` });
  expect(await read('innerWidth')).toBeGreaterThan(900);
  await page.waitForTimeout(600);
  await shot('phone-wide');
  await tapped();
  await expect.poll(() => read('log.includes("click")')).toBe(true);
  await field.click({ position: await at('#pick') });
  await list.getByRole('option', { name: '山顶' }).click();
  expect(await read('pick.value')).toBe('山顶');

  // The model changes it as well. Other browsers are not affected.
  expect(await run('browser_device', { device: 'Galaxy S24' })).toContain('Device: Galaxy S24 (360x780)');
  await expect(device).toHaveText('Galaxy S24');
  expect(await state()).toMatchObject({ agent: 'Android', mobile: true });
  await run('browser_open', { url: `${address}phone`, forceNew: true });
  expect(await state()).toMatchObject({ agent: 'computer', touch: false });
  await expect(device).toHaveText('电脑');
  const image = await ask('tool', { ...project, name: 'browser_screenshot', args: { browser: 1 } });
  expect(image.content[1].data.length).toBeGreaterThan(1000);
  await expect(device).toHaveText('Galaxy S24');
  await expect(run('browser_device', { device: 'Nokia' })).rejects.toThrow('Unknown device.');

  await page.emulateMedia({ colorScheme: 'dark' });
  await page.setViewportSize({ width: 320, height: 720 });
  await page.getByRole('button', { name: '聊天菜单' }).click();
  await page.getByRole('button', { name: '项目工具', exact: true }).click();
  await page.waitForTimeout(1000);
  expect(await panel.evaluate(e => e.scrollWidth - e.clientWidth)).toBeLessThanOrEqual(1);
  await shot('phone-narrow');
  await page.setViewportSize({ width: 1460, height: 850 });

  await run('browser_navigate', { url: `${address}phone` });
  expect(await run('browser_device', { device: 'desktop' })).not.toContain('Device:');
  await widen(page);
  await expect.poll(async () => (await state()).width).toBeGreaterThan(640);
  expect(await state()).toMatchObject({ agent: 'computer', touch: false, ratio: 2, mobile: computer.mobile, coarse: false });
  expect(await read('localStorage.who')).toBe('me');
  expect(errors).toEqual([]);
});

test('Browser input: addresses, keys and merged events', () => {
  expect(['localhost:5173', '127.0.0.1/a', 'example.com', 'https://a.b/c', 'javascript:alert(1)', 'file:///x', 'two words', ''].map(pageAddress))
    .toEqual(['http://localhost:5173/', 'http://127.0.0.1/a', 'https://example.com/', 'https://a.b/c', undefined, undefined, undefined, undefined]);
  const key = (key: string, more = {}) => pageKey({ key, keyCode: 0, isComposing: false, altKey: false, ctrlKey: false, metaKey: false, shiftKey: false, ...more });
  expect([key('a'), key('é'), key('a', { metaKey: true }), key('v', { metaKey: true }), key('Enter', { shiftKey: true }), key('n', { isComposing: true }), key('F5')])
    .toEqual(['a', undefined, 'Meta+a', undefined, 'Shift+Enter', undefined, undefined]);
  const queue: PageEvent[] = [];
  for (const x of [1, 2]) enqueue(queue, { kind: 'move', x, y: 0, at: x });
  for (const dy of [3, 4]) enqueue(queue, { kind: 'wheel', x: 0, y: 0, dx: 0, dy });
  expect(queue).toEqual([{ kind: 'move', x: 2, y: 0, at: 2 }, { kind: 'wheel', x: 0, y: 0, dx: 0, dy: 7 }]);
});
