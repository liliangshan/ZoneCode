import assert from 'node:assert/strict';
import { spawn, spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { once } from 'node:events';
import { mkdir, mkdtemp, readFile, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import { createInterface } from 'node:readline';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { chromium, webkit, expect } from '@playwright/test';
import { preview } from 'vite';

const root = fileURLToPath(new URL('../../', import.meta.url));
const source = join(root, 'tests/fixtures/website/index.html');
const original = await readFile(source, 'utf8');
const stages = ['before', 'drawer', 'compact'];
const desktop = { width: 1040, height: 720 }, phone = { width: 360, height: 720 };
const observer = await readFile(join(root, 'src-tauri/src/workspace/preview/observe.js'), 'utf8');
const output = join(root, 'tests/.data');
await mkdir(output, { recursive: true });
const dir = await mkdtemp(join(output, 'm4-5-'));
console.log(`Evidence: ${dir}`);

/** Keep evidence hashes independent of machine paths, profile names and timestamps. */
function sha(bytes) { return createHash('sha256').update(bytes).digest('hex'); }

/** Generate standard unified diffs from the verified bytes, never from intended replacements. */
async function diff(from, to) {
  const result = spawnSync('git', ['diff', '--no-index', '--no-ext-diff', '--no-textconv', '--no-color',
    '--', `${from}/index.html`, `${to}/index.html`], { cwd: dir, encoding: 'utf8' });
  assert.equal(result.status, 1, 'Expected a real, nonempty file change');
  assert.match(result.stdout, /^diff --git /);
  await writeFile(join(dir, `${to}.diff`), result.stdout);
}

/** Compare visible desktop controls and content boxes as well as the pixels from each engine. */
async function desktopState(page, stage, name) {
  await expect(page.getByRole('navigation')).toBeVisible();
  await expect(page.locator('[aria-controls=navigation]')).toBeHidden();
  await expect(page.locator('#dismiss')).toBeHidden();
  await expect(page.locator('nav a')).toHaveText(['Trails', 'Packing checklist']);
  const boxes = await page.evaluate(async () => {
    await document.fonts.ready;
    return [...document.querySelectorAll('header,.bar,strong,nav,nav a,main,h1,#note,section')].map(el => {
      const { x, y, width, height } = el.getBoundingClientRect();
      return [el.id || el.tagName, x, y, width, height];
    });
  });
  const png = await page.screenshot({ path: join(dir, `${name}-${stage}-desktop.png`) });
  return { boxes, pngSha256: sha(png) };
}

/** Wait for the page's responsive listener, not just the resized browser viewport. */
async function resize(page, size) {
  await page.evaluate(() => {
    delete document.body.dataset.breakpoint;
    const mq = matchMedia('(max-width: 640px)');
    mq.addEventListener('change', () => { document.body.dataset.breakpoint = String(mq.matches); }, { once: true });
  });
  await page.setViewportSize(size);
  await expect(page.locator('body')).toHaveAttribute('data-breakpoint', String(size.width <= 640));
}

/** Drive the actual page returned by the CLI. No CSS injection, HTML repair or prebuilt after-image. */
async function inspectStage(browser, name, stage, baseline) {
  const page = await browser.newPage({ viewport: desktop, locale: 'en-US', deviceScaleFactor: 1 });
  const errors = [], external = [];
  page.on('pageerror', e => errors.push(e.message));
  await page.route(/^https?:/, route => { external.push(route.request().url()); return route.abort(); });
  await page.addInitScript({ content: observer });
  try {
    await page.goto(pathToFileURL(join(dir, stage, 'index.html')).href);
    const layout = await desktopState(page, stage, name);
    if (baseline) assert.deepEqual(layout, baseline, `${name} desktop changed at ${stage}`);
    const nav = page.getByRole('navigation'), menu = page.getByRole('button', { name: 'Menu', exact: true });
    const note = page.getByLabel('Trip note');
    const marker = 'River walk · Sunday';
    await note.fill(marker);
    const first = await page.evaluate(() => window.__zonePreview().page);
    await resize(page, phone);
    await expect(nav).toBeHidden(); await expect(menu).toBeVisible();
    const heading = await page.locator('h1').boundingBox();
    await menu.hover();
    const command = await page.evaluate(() => {
      const state = window.__zonePreview();
      const menu = state.controls.find(c => c.name === 'Menu');
      return { page: state.page, target: menu?.target };
    });
    assert.equal(command.page, first); assert.ok(command.target);
    assert.equal((await page.evaluate(arg => window.__zonePreview(arg), command)).clicked, true);
    await expect(nav).toBeVisible(); await expect(menu).toHaveAttribute('aria-expanded', 'true');
    const panel = await nav.evaluate(el => {
      const box = el.getBoundingClientRect();
      const [a, b] = [...el.querySelectorAll('a')].map(link => link.getBoundingClientRect());
      return { position: getComputedStyle(el).position, left: box.left, right: box.right, top: box.top,
        bottom: box.bottom, gap: b.top - a.bottom, viewportWidth: innerWidth, viewportHeight: innerHeight };
    });
    if (stage === 'before') {
      assert.notEqual(panel.position, 'fixed');
      assert.ok((await page.locator('h1').boundingBox()).y > heading.y);
    } else {
      assert.equal(panel.position, 'fixed'); assert.ok(panel.left > 0);
      assert.equal(panel.right, phone.width); assert.equal(panel.top, 0); assert.equal(panel.bottom, phone.height);
      assert.equal(panel.gap, stage === 'drawer' ? 16 : 8);
      assert.deepEqual(await page.locator('h1').boundingBox(), heading, 'Drawer pushed the content');
      await expect(page.getByRole('button', { name: 'Close menu' })).toBeFocused();
    }
    await page.mouse.move(1, 1);
    const mobilePng = await page.screenshot({ path: join(dir, `${name}-${stage}-phone.png`) });
    if (stage === 'before') await menu.click();
    else {
      await page.getByRole('button', { name: 'Close menu' }).click();
      await expect(nav).toBeHidden(); await expect(menu).toBeFocused();
      await menu.press('Enter'); await expect(nav).toBeVisible(); await page.keyboard.press('Escape');
      await expect(nav).toBeHidden(); await expect(menu).toBeFocused();
      await menu.click(); await expect(nav).toBeVisible(); await page.mouse.click(8, 120); await expect(nav).toBeHidden();
      await menu.click(); await nav.getByRole('link', { name: 'Trails' }).click(); await expect(page).toHaveURL(/#trails$/);
      await expect(nav).toBeHidden();
      await page.setViewportSize({ width: 320, height: 640 }); await menu.click();
      await nav.locator('a').last().evaluate(link => { link.textContent = 'LongNavigationLabel'.repeat(8); });
      assert.equal(await page.evaluate(() => document.documentElement.scrollWidth), 320);
      assert.ok(await nav.locator('a').last().evaluate(el => el.scrollWidth <= el.clientWidth + 1));
      await nav.locator('a').last().evaluate(link => { link.textContent = 'Packing checklist'; });
    }
    await resize(page, desktop); await expect(menu).toBeHidden(); await expect(nav).toBeVisible();
    await expect(page.locator('#dismiss')).toBeHidden(); await expect(note).toHaveValue(marker);
    assert.equal(await page.evaluate(() => window.__zonePreview().page), first);
    assert.deepEqual(external, []); assert.deepEqual(errors, []);
    return { desktop: layout, phone: { ...panel, pngSha256: sha(mobilePng) }, sameDocument: true, noteRetained: true };
  } finally { await page.close(); }
}

/** Pass the native failure receipt and actual four-row transcript to the built desktop UI through a
 * test-only IPC adapter. Never display a browser success on the simulated unavailable branch. */
async function failureView(browser, name, url, receipt) {
  const page = await browser.newPage({ locale: 'zh-CN', viewport: {width:1320,height:790} });
  const errors = [];
  page.on('pageerror', error => errors.push(error.message));
  await page.addInitScript(({ messages, previewFailure }) => {
    if (window !== top) return;
    const projectId = crypto.randomUUID(), calls = [];
    Object.assign(window, { isTauri: true, demoCalls: calls, __TAURI_INTERNALS__: {
      transformCallback: () => 1, unregisterCallback: () => {},
      /** Serve only the isolated site's history. Reject every execution or automatic retry. */
      async invoke(command, args) {
        if (command === 'list_projects') return [{ projectId, displayName:'Field Notes', path:'/demo/website', state:'open' }];
        if (command === 'runtime_states' || command === 'list_providers') return [];
        if (command === 'list_files' && args.projectId === projectId && args.path === '') return [{name:'index.html',directory:false}];
        if (command === 'read_file' && args.projectId === projectId && args.path === 'index.html') return '<main>Field Notes</main>';
        if (command === 'load_preferences') return null;
        if (command === 'load_area' && args.projectId === projectId && args.chatArea === 'main') return { ...args, state:'open',
          messages: messages.map((text, i) => ({ id:`demo-${i}`, role:i%2 ? 'assistant' : 'user', createdAt: 1797292800000+i,
            segments:[{id:'body',kind:'text',text}] })), draft:{text:'',attachments:[]},
          queue:{queueId:crypto.randomUUID(),version:1,paused:null,items:[]} };
        calls.push(command);
        if (command === 'preview_action' && args.scope.projectId === projectId && args.action.kind === 'open'
          && args.action.path === 'index.html') throw previewFailure;
        throw 'unexpected';
      },
    } });
  }, receipt);
  try {
    await page.goto(url); await page.locator('[data-area=main]').click();
    const transcript = page.frameLocator('iframe').locator('[data-role=messages]');
    for (const line of receipt.messages) await expect(transcript).toContainText(line);
    const entry = page.getByRole('treeitem', { name:'index.html', exact:true }); await entry.hover(); await entry.click();
    const panel = page.locator('.source-view');
    const alert = panel.getByRole('alert'); await expect(alert).toHaveCount(1);
    await expect(alert).toContainText('无法预览此网页，已显示源码。');
    await expect(panel.locator('.source-text')).toContainText('<main>Field Notes</main>');
    await expect(panel.locator('.preview-slot,.preview-output,img')).toHaveCount(0);
    const text = await alert.innerText();
    await page.screenshot({ path:join(dir,`${name}-unavailable.png`) });
    await page.setViewportSize({width:320,height:740});
    await page.getByRole('button', { name: '聊天菜单' }).click();
  await page.getByRole('button', { name: '项目工具', exact: true }).click(); await expect(alert).toBeVisible();
    assert.ok(await panel.evaluate(el => el.scrollWidth - el.clientWidth <= 1));
    await page.screenshot({path:join(dir,`${name}-narrow.png`)});
    await page.getByRole('button',{name:'收起右栏'}).click(); await expect(transcript).toContainText(receipt.messages[3]);
    assert.deepEqual(await page.evaluate(() => window.demoCalls), ['preview_action']);
    assert.deepEqual(errors, []);
    return { text, attempts: 1, replayedEdits: 0, verified: false };
  } finally { await page.close(); }
}

/** Run a single native session, releasing each checkpoint only after both browser checks have passed. */
async function run() {
  const browsers = new Map(), results = {}, versions = [];
  let server, child, closed, receipt;
  try {
    for (const engine of [chromium, webkit]) {
      const browser = await engine.launch();
      browsers.set(engine.name(), browser); results[engine.name()] = { version: browser.version() };
    }
    child = spawn('cargo', ['test','--manifest-path','src-tauri/Cargo.toml','--offline','--locked','--lib',
      'runtime::tests::controls::demo::mobile_drawer_follow_up','--','--exact','--ignored','--nocapture'],
      { cwd:root, env:{ ...process.env, ZONECODE_DEMO_EVIDENCE:'1' }, stdio:['pipe','pipe','inherit'], timeout:150000 });
    closed = once(child,'close');
    child.stdin.on('error', err => { if (err.code !== 'EPIPE') console.error(err.message); });
    for await (const line of createInterface({input:child.stdout,crlfDelay:Infinity})) {
      if (line.startsWith('ZC_DEMO ')) { receipt = JSON.parse(line.slice(8)); continue; }
      if (!line.startsWith('ZC_PAGE ')) continue;
      const {stage, html} = JSON.parse(line.slice(8));
      assert.equal(stage, stages[versions.length]);
      if (stage === 'before') assert.equal(html, original);
      if (stage === 'compact') assert.equal(html, versions[1].replace('    gap: 16px;', '    gap: 8px;'));
      await mkdir(join(dir,stage)); await writeFile(join(dir,stage,'index.html'),html,{flag:'wx'});
      if (versions.length) await diff(stages[versions.length-1],stage);
      versions.push(html);
      for (const [name,browser] of browsers) {
        const metrics=await inspectStage(browser,name,stage,results[name].before?.desktop);
        results[name][stage] = metrics;
        console.log(`${name} ${stage}: ${metrics.phone.position}, gap=${metrics.phone.gap}px, desktop=${metrics.desktop.pngSha256.slice(0,12)}`);
      }
      child.stdin.write(`${stage}\n`);
    }
    assert.deepEqual(await closed,[0,null]); assert.equal(versions.length,3); assert.equal(receipt?.turns,2);
    assert.equal(receipt.previewFailure,'editedUnverified'); assert.ok(receipt.fileRetained && receipt.queueUnchanged);
    assert.equal(receipt.messages[2], '间距再小一点。');
    server = await preview({root, preview:{host:'127.0.0.1',port:0,strictPort:true,open:false},logLevel:'error'});
    const url=`http://127.0.0.1:${server.httpServer.address().port}/`;
    for (const [name,browser] of browsers) results[name].unavailable=await failureView(browser,name,url,receipt);
    assert.equal(await readFile(source,'utf8'), original);
    const evidence = { platform:process.platform, architecture:process.arch, node:process.version, ...receipt,
      htmlSha256:Object.fromEntries(stages.map((stage,i)=>[stage,sha(versions[i])])), results,
      scope:'Installed CLI with scripted loopback. Browser regression and injected preview failure, not a native WebView handoff.' };
    await writeFile(join(dir,'results.json'),JSON.stringify(evidence,null,2)+'\n',{flag:'wx'});
    console.log('PASS: two authorized edits, browser checkpoints, unchanged desktop, unverified preview on failure');
  } finally {
    if (child && child.exitCode === null && child.signalCode === null) child.stdin.end();
    await Promise.allSettled([...browsers.values()].map(browser => browser.close()));
    if (server) await server.close();
    if (closed) await closed;
  }
}

await run();
