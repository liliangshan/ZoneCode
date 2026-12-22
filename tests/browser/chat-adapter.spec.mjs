import { expect, test } from '@playwright/test';
import { riverPng } from './riverPng';
import { linkLayout, linkSample } from './inlineLinks';
import {address,layoutSegments,layoutStage,layoutUser,tickLayout,userReport,userRows,expectedUser,literalRows} from './tickLinks';
import {boundaryText,checkLiteralBoundaries,checkExampleDraft,checkExamples,checkProse,complete,copyExample,exampleRows,exampleSegments,exampleUser,partial,selectExample} from './tickExamples';
import { composerLayout, localeControls } from './composerLocale.mjs';

test.use({ serviceWorkers: 'block', screenshot: 'off' });

// Serve just the outer container. Mount the production iframe, scripts and styles, not a renderer stub.
async function mount(page, baseURL, mode) {
  let blocked = 0;
  await page.context().route('**/*', route => {
    const url = new URL(route.request().url());
    if (url.origin !== new URL(baseURL).origin) { blocked++; return route.abort(); }
    if (url.pathname === '/adapter-test') return route.fulfill({ contentType: 'text/html',
      body: '<!doctype html><main style="width:760px;height:720px"></main>' });
    return route.continue();
  });
  await page.addInitScript(() => {
    if (window === top) return;
    Object.defineProperty(window, 'startChat', { configurable: true, set(start) {
      Object.defineProperty(window, 'startChat', { value(host, root, signal) {
        // Retain the outgoing callbacks like a late host reply, without installing production hooks.
        parent.ports.push({ host, signal });
        return start(host, root, signal);
      } });
    } });
  });
  await page.goto('/adapter-test');
  const ready = await page.evaluate(async ({ mode, png }) => {
    const { mountChat } = await import('/packages/chat-ui/index.js');
    window.ports = [];
    const counts = window.counts = { ready: 0, disposed: 0, scans: 0, reads: 0, opens: 0, other: 0 };
    const adapter = { open(view, receive) {
      if (view === 'main') {
        window.oldReceive = receive;
        const messages = mode === 'reading' ? Array.from({length: 32}, (_, i) => i === 12
          ? { id: 'edit', role: 'user', createdAt: i + 1, text: 'Edit this sample', segments: [] }
          : { id: `row-${i}`, role: 'assistant', createdAt: i + 1,
              segments: [{id: 'body', kind: 'text', text: 'Wrapped sample text. '.repeat(i === 16 ? 110 : 14)}] })
          : [{ id: 'row', role: 'assistant', createdAt: 1,
              segments: [{ id: 'result', kind: 'tool', tool: { name: 'Read', status: 'success', imageTokens: ['sample'] } }] }];
        receive({ type: 'session/init', replace: true, messages });
      }
      return {
        desktop: ['reading', 'dialogs', 'queue'].includes(mode),
        modelPicker: mode === 'queue', areaPolicy: mode === 'dialogs' || mode === 'queue',
        historyMode: mode === 'dialogs' || mode === 'queue' ? 'saved' : undefined,
        postMessage(message) {
          if (message.type === 'webview/ready') counts.ready++;
          if (message.type === 'taskFlow/restoreChoice') (window.choices ??= []).push(message.choice);
          if (message.type === 'remoteOffice/open') receive({ type: 'remoteOffice/prompt', sessionId: message.sessionId,
            promptId: 'sample', prompt: { kind: 'info', boundRoute: 'global', scanSites: { global: 'offline' } } });
          if (['remoteOffice/reply', 'queue/submit', 'user/resend', 'clipboard/write'].includes(message.type)) counts.other++;
        },
        dispose() { counts.disposed++; },
      };
    } };
    const callbacks = mode === 'absent' ? {} : {
      resolveImage(file) {
        if (file !== 'global-web.png') { counts.other++; return; }
        counts.scans++;
        if (mode === 'resolved') return png;
      },
      async resolveChatImage(token) {
        if (token !== 'sample') { counts.other++; return; }
        counts.reads++;
        if (mode === 'delayed' && counts.reads === 1) await new Promise(resolve => { window.finish = resolve; });
        if (mode !== 'missing') return { url: png, open() { counts.opens++; } };
      },
    };
    window.chat = mountChat(document.querySelector('main'), { adapter, view: 'main', page: '/chat/index.html', queueEnabled: mode !== 'legacy', ...callbacks });
    return window.chat.ready;
  }, { mode, png: await riverPng(page) });
  expect(ready).toBe(true);
  return { frame: page.frameLocator('iframe'), counts: () => page.evaluate(() => window.counts), blocked: () => blocked };
}

// Use the real mounted list and ResizeObserver. Only the browser hit-test is
// controlled; no direct call to readingLine or production-only test hooks.
async function readingPane(page, baseURL) {
  const errors = [];
  page.on('pageerror', e => errors.push(e.name));
  const { frame, counts, blocked } = await mount(page, baseURL, 'reading');
  const list = frame.locator('[data-role=messages]');
  await expect(list.locator('[data-role=assistant]')).toHaveCount(31);
  // Mirror the shell's hot return before scrolling. This supersedes initial
  // history's deferred bottom corrections; never restore during a resize.
  await page.evaluate(() => window.chat.restoreDraft(window.chat.captureDraft()));
  const settle = () => list.evaluate(async () => {
    for (let i=0; i<3; i++) await new Promise(resolve => requestAnimationFrame(resolve));
  });
  const resize = async width => {
    await page.locator('main').evaluate((el, w) => { el.style.width = `${w}px`; }, width);
    await expect.poll(() => list.evaluate(el => el.ownerDocument.body.clientWidth)).toBe(width);
    await settle();
  };
  await settle();
  const verify = async () => {
    expect(errors).toEqual([]);
    expect(await counts()).toMatchObject({ready: 1, disposed: 0, other: 0});
    expect(blocked()).toBe(0);
  };
  return { frame, list, settle, resize, verify };
}

const rowTop = row => row.evaluate(el => el.getBoundingClientRect().top - el.parentElement.getBoundingClientRect().top);

for (const mode of ['null', 'stale', 'outside', 'textarea', 'invalidated', 'legacy']) {
  test(`Z35 R-M1 ${mode} caret falls back to the visible row`, async ({ page, baseURL }, info) => {
    const { frame, settle, resize, verify } = await readingPane(page, baseURL);
    const editing = mode === 'textarea';
    const row = frame.locator(editing ? '[data-id=edit]' : '[data-id=row-16]');
    const field = editing ? row.locator('textarea') : frame.locator('[data-role=composer]');
    if (editing) {
      await row.hover();
      await row.locator('.userMessageActions_07S1Yg .userMessageActionBtn_07S1Yg').press('Enter');
      await expect(field).toBeFocused();
    }
    const draft = editing ? 'Unsent edit. '.repeat(60) : 'Unsaved draft';
    await field.fill(draft);
    await field.evaluate(el => el.setSelectionRange(2, 8, 'backward'));
    await settle();
    const hits = await row.evaluate((el, mode) => {
      const doc = el.ownerDocument, list = el.parentElement;
      const text = el.querySelector('p')?.firstChild;
      const empty = doc.createTextNode('');
      if (mode === 'null') el.append(empty);
      const stats = { hits: 0, created: 0, starts: 0, collapsed: 0 };
      const create = doc.createRange.bind(doc);
      const legacy = { startContainer: text, startOffset: text?.length + 1, collapse() { stats.collapsed++; } };
      Object.defineProperty(doc, 'caretRangeFromPoint', {value: () => { stats.hits++; return legacy; }});
      let point;
      Object.defineProperty(doc, 'caretPositionFromPoint', {value: mode === 'legacy' ? undefined : () => {
        stats.hits++;
        return point;
      }});
      doc.createRange = () => {
        stats.created++;
        const range = create(), start = range.setStart.bind(range);
        range.setStart = (node, offset) => {
          stats.starts++;
          if (mode === 'invalidated') throw new DOMException('stale text', 'IndexSizeError');
          start(node, offset);
        };
        return range;
      };
      const points = {
        null: [[null, 0], [empty, 0]],
        stale: text && [-1, text.length + 1, 1.5, NaN, Infinity, undefined].map(n => [text, n]),
        outside: [[doc.createTextNode('detached'), 1], [list.querySelector('[data-id=row-2] p').firstChild, 1]],
        textarea: [[el.querySelector('textarea'), 8]],
        invalidated: [[text, 7]],
        legacy: [[null, 0]],
      }[mode];
      list.scrollTop += el.getBoundingClientRect().top - list.getBoundingClientRect().top + 48;
      for (const [offsetNode, offset] of points) {
        point = { offsetNode, offset };
        list.dispatchEvent(new Event('scroll'));
      }
      return stats;
    }, mode);
    await settle();
    const top = await rowTop(row);
    expect(Math.abs(top + 48)).toBeLessThanOrEqual(1);
    expect(hits.hits).toBe(({stale: 6, outside: 2, null: 2})[mode] ?? 1);
    const attempts = Number(mode === 'invalidated');
    expect.soft([hits.created, hits.starts, hits.collapsed]).toEqual([attempts, attempts, 0]);
    for (const width of [320, 760]) {
      await resize(width);
      expect.soft(Math.abs(await rowTop(row) - top)).toBeLessThanOrEqual(1);
      await expect(field).toHaveValue(draft);
      expect(await field.evaluate(el => [el.selectionStart, el.selectionEnd, el.selectionDirection])).toEqual([2, 8, 'backward']);
      await expect(field).toBeFocused();
      if (editing) {
        const list = frame.locator('[data-role=messages]');
        expect(await list.evaluate(el => el.scrollWidth - el.clientWidth)).toBeLessThanOrEqual(1);
        await info.attach(`rm1-editor-${width}.png`, { contentType: 'image/png', body: await list.screenshot({ animations: 'disabled' }) });
      }
    }
    if (editing) {
      await field.press('Escape');
      await expect(row.locator('.userMessageActions_07S1Yg .userMessageActionBtn_07S1Yg')).toBeFocused();
      await expect(row).toHaveText('Edit this sample');
    }
    await verify();
  });
}

test('Z35 R-M1 text boundaries are legal and unavailable hit tests are optional', async ({ page, baseURL }) => {
  const { frame, settle, verify } = await readingPane(page, baseURL);
  const stats = await frame.locator('[data-id=row-16]').evaluate(el => {
    const list = el.parentElement, doc = el.ownerDocument, text = el.querySelector('p').firstChild;
    const create = doc.createRange.bind(doc), used = [];
    doc.createRange = () => {
      const range = create(), set = range.setStart.bind(range);
      range.setStart = (node, n) => { used.push([node === text, n]); set(node, n); };
      return range;
    };
    list.scrollTop += el.getBoundingClientRect().top - list.getBoundingClientRect().top + 48;
    const scroll = () => list.dispatchEvent(new Event('scroll'));
    for (const offset of [0, text.length]) {
      Object.defineProperty(doc, 'caretPositionFromPoint', {configurable: true, value: () => ({offsetNode: text, offset})});
      scroll();
    }
    Object.defineProperty(doc, 'caretPositionFromPoint', {value: undefined});
    Object.defineProperty(doc, 'caretRangeFromPoint', {value: undefined});
    scroll();
    return {used, length: text.length};
  });
  expect(stats.used).toEqual([[true, 0], [true, stats.length]]);
  await settle();
  await verify();
});

for (const legacy of [false, true]) {
  test(`Z35 R-M1 wrapped text retains the character and selection, legacy=${legacy}`, async ({ page, baseURL }) => {
    const { frame, list, settle, resize, verify } = await readingPane(page, baseURL);
    const row = frame.locator('[data-id=row-16]');
    await row.evaluate((el, legacy) => {
      const doc = el.ownerDocument, list = el.parentElement, node = el.querySelector('p').firstChild;
      const offset = 460;
      const marker = doc.createRange();
      marker.setStart(node, offset); marker.collapse(true);
      const selection = doc.getSelection();
      selection.setBaseAndExtent(node, offset + 7, node, offset);
      const reading = window.reading = { marker, hits: 0 };
      Object.defineProperty(doc, 'caretPositionFromPoint', {value: legacy ? undefined : () => {
        reading.hits++; return {offsetNode: node, offset};
      }});
      Object.defineProperty(doc, 'caretRangeFromPoint', {value: () => { reading.hits++; return marker.cloneRange(); }});
      list.scrollTop += marker.getBoundingClientRect().top - list.getBoundingClientRect().top - 9;
      list.dispatchEvent(new Event('scroll'));
    }, legacy);
    await settle();
    const position = () => list.evaluate(el => {
      const {marker, hits} = window.reading, selection = el.ownerDocument.getSelection();
      return {y: marker.getBoundingClientRect().top - el.getBoundingClientRect().top, hits,
        anchor: selection.anchorOffset, focus: selection.focusOffset, same: selection.anchorNode === marker.startContainer};
    });
    const before = await position(), top = await rowTop(row);
    expect(before.hits).toBeGreaterThan(0);
    for (const width of [320, 760]) {
      await resize(width);
      const after = await position();
      expect(Math.abs(after.y - before.y)).toBeLessThanOrEqual(1);
      expect(after).toMatchObject({anchor: 467, focus: 460, same: true});
      if (width === 320) expect(Math.abs(await rowTop(row) - top)).toBeGreaterThan(24);
    }
    await list.evaluate(el => { el.scrollTop = el.scrollHeight; });
    await settle();
    for (const width of [320, 760]) {
      await resize(width);
      expect(await list.evaluate(el => Math.abs(el.scrollHeight - el.clientHeight - el.scrollTop))).toBeLessThanOrEqual(1);
    }
    await verify();
  });
}

for (const mode of ['resolved', 'missing', 'absent']) test(`Z33 scan filename and Read token: ${mode}`, async ({ page, baseURL }) => {
  const { frame, counts, blocked } = await mount(page, baseURL, mode);
  const thumb = frame.locator('.chat-read-images .chat-image-preview');
  await expect(frame.locator('.chat-read-images')).toHaveCount(1);
  expect(await counts()).toMatchObject({ ready: 1, scans: 0, reads: Number(mode !== 'absent'), opens: 0, other: 0 });
  if (mode === 'resolved') {
    await expect(thumb.locator('img')).toBeVisible();
    await thumb.hover(); await thumb.press('Enter');
  } else await expect(frame.locator('.chat-read-images button, .chat-read-images img')).toHaveCount(0);
  await frame.locator('[data-role=remote-office-open]').click();
  const entry = frame.locator('.remote-scan__entry').first();
  await entry.hover(); await entry.press('Space');
  const popup = frame.locator('.remote-scan-popup');
  if (mode === 'resolved') {
    await expect.poll(() => popup.locator('img').evaluate(el => el.naturalWidth)).toBe(900);
  } else {
    await expect(popup.locator('img')).toHaveCount(0);
    await expect(popup.locator('small')).toHaveText('Code unavailable');
  }
  await page.keyboard.press('Escape'); await expect(entry).toBeFocused();
  await page.keyboard.press('Escape'); await expect(frame.locator('dialog[open]')).toHaveCount(0);
  expect(await counts()).toMatchObject({ scans: Number(mode !== 'absent'), reads: Number(mode !== 'absent'),
    opens: Number(mode === 'resolved'), other: 0 });
  await page.evaluate(() => window.chat.unmount());
  expect((await counts()).disposed).toBe(1);
  expect(blocked()).toBe(0);
});

test('Z28 R-M2 isolated extension port only receives explicit project-relative file requests', async ({page, baseURL}, info) => {
  const errors = [];
  page.on('pageerror', e => errors.push(e.name));
  const { frame, blocked, counts } = await mount(page, baseURL, 'missing');
  const paths = ['docs/guide.md', './reports/本地 笔记.md', 'index.ts', 'src/' + 'long-name-'.repeat(9) + '.ts'];
  const plain = ['/fixture/guide.md', '~/guide.md', '../guide.md', 'docs/../guide.md', 'D:\\fixture\\guide.md',
    'D:/fixture/guide.md', '//remote.invalid/share.md', 'docs\\guide.md', 'https://docs.invalid/guide.md',
    'www.docs.invalid', 'not a file', 'docs//guide.md', 'notes:chapter', 'docs/guide.md#L2', 'docs/%20.md'];
  await page.evaluate(async ({paths, plain}) => {
    const { mountChat } = await import('/packages/chat-ui/index.js');
    const { vscodeAdapter } = await import('/packages/chat-ui/adapters/vscode.js');
    const opens = window.opens = [];
    window.acquireVsCodeApi = () => ({ getState() {}, setState() {}, postMessage(m) {
      if (m.type === 'file/open') opens.push([m.markdown, m.path, m.line ?? null, m.endLine ?? null]);
    }});
    window.chat = mountChat(document.querySelector('main'), {adapter: vscodeAdapter(), view:'main', page:'/chat/index.html'});
    await window.chat.ready;
    const segments = [];
    const card = (name, input) => segments.push({kind:'tool', id:'card-' + segments.length,
      tool: {name, status:'success', input, resultText: '![preview](https://images.invalid/sample.png "sample")'}});
    card('Read', {file_path: paths[0], offset: 7});
    card('Lookup', {file_path: paths[0], notebook_path: paths[1], path: paths[2], filename: paths[3]});
    for (const path of plain) card('Lookup', {path});
    for (const file_path of [...plain, [paths[0]]]) card('Read', {file_path});
    window.dispatchEvent(new MessageEvent('message', {data:{type:'from-extension', message:{type:'session/init', replace:true,
      messages:[{id:'tools', role:'assistant', createdAt:1, segments}]}}}));
  }, {paths, plain});
  const row = frame.locator('[data-id=tools]'), toggles = row.locator('.toolSummary_ZUQaOA');
  await expect(toggles).toHaveCount(3 + 2 * plain.length);
  const open = () => page.evaluate(() => window.opens);
  expect(await open()).toEqual([]);
  await toggles.first().hover(); await toggles.first().press('Enter'); await toggles.nth(1).press('Space');
  await toggles.evaluateAll(buttons => buttons.slice(2).forEach(button => button.click()));
  const links = row.locator('.toolFileLink_ZUQaOA');
  expect.soft(await links.evaluateAll(nodes => nodes.map(el => el.title))).toEqual([paths[0], ...paths]);
  expect.soft(await row.locator('[data-tool-name=Lookup]').evaluateAll((cards, texts) =>
    cards.slice(1).every((el,i) => !el.querySelector('a') &&
      JSON.parse(el.querySelector('.toolBodyRowContent_ZUQaOA pre').textContent).path === texts[i]), plain)).toBe(true);
  expect.soft(await row.locator('[data-tool-name=Read]').evaluateAll((cards, texts) =>
    cards.slice(1).every((el,i) => !el.querySelector('a') && el.textContent.includes(texts[i])), [...plain, paths[0]])).toBe(true);
  await expect(row.locator('a[href], img')).toHaveCount(0);
  expect(await open()).toEqual([]);
  const card = row.locator('[data-tool-name=Lookup]').first();
  await expect(card.locator('a')).toHaveCount(paths.length);
  for (const width of [320,760]) {
    await page.locator('main').evaluate((el,w) => {el.style.width = `${w}px`;}, width);
    await expect.poll(() => card.evaluate(el => el.ownerDocument.body.clientWidth)).toBe(width);
    await links.nth(1).hover(); await links.nth(1).focus();
    const label = links.last().locator('span');
    expect(await label.evaluate(el => el.scrollWidth > el.clientWidth && getComputedStyle(el).textOverflow === 'ellipsis')).toBe(true);
    await expect(links.last()).toHaveAttribute('title', paths[3]);
    expect(await card.evaluate(el => Math.max(...[el, el.ownerDocument.documentElement, el.closest('[data-role=messages]')]
      .map(n => n.scrollWidth - n.clientWidth)))).toBeLessThanOrEqual(1);
    await info.attach(`rm2-tools-${width}.png`, {contentType:'image/png', body:await card.screenshot({animations:'disabled'})});
  }
  await links.first().evaluate(el => {
    const selection = el.ownerDocument.getSelection();
    selection.selectAllChildren(el); el.click(); selection.removeAllRanges();
  });
  expect(await open()).toEqual([]);
  await links.first().press('Enter'); await links.nth(2).click();
  expect(await open()).toEqual([[false,paths[0],7,null], [false,paths[1],null,null]]);
  await links.first().evaluate(el => { window.parent.oldLink = el; });
  await page.evaluate(async () => { await window.chat.switchView('parallel'); window.oldLink.click(); });
  expect((await open()).length).toBe(2);
  expect(await counts()).toMatchObject({disposed:1, other:0});
  expect(errors).toEqual([]); expect(blocked()).toBe(0);
});

const cacheFallback = {'zh-cn':'本次响应使用的模型','zh-tw':'本次回應使用的模型',ja:'この応答で使用したモデル',ko:'이 응답에 사용된 모델',
  fr:'le modèle utilisé pour cette réponse',de:'das für diese Antwort verwendete Modell',en:'the model used for this response'};
test('R-L1 cache steps preserve the selected model, locale fallback and the matching opener', async ({page,baseURL},info) => {
  const {frame,blocked} = await mount(page,baseURL,'dialogs');
  await page.evaluate(() => {
    const messages = ['a','b'].map(id => ({id,role:'assistant',createdAt:1,segments:[
      {kind:'text',id:'text',text:'Sample'},
      {kind:'usage',id:'usage',native:true,usage:{model:id === 'b' ? 'local<{model}>$&' + 'long'.repeat(26) : undefined,
        inputTokens:10,outputTokens:3,cacheReadInputTokens:1,cacheCreationInputTokens:0}},
    ]}));
    window.oldReceive({type:'session/init',replace:true,messages});
  });
  const modal = frame.locator('[data-role=cache-solution-dialog]'), close = modal.locator('[data-role=cache-solution-close]');
  for (const id of ['a','b']) {
    const trigger = frame.locator(`[data-id=${id}] .assistantUsageFooter_07S1Yg button`);
    await trigger.hover(); await trigger.press('Enter'); await expect(close).toBeFocused();
    const variants = new Set();
    for (const [code,unknown] of Object.entries(cacheFallback)) {
      await page.evaluate(code => {
        document.querySelector('main').style.width = '320px';
        window.chat.updateTheme(code === 'de' ? 'light' : 'dark'); window.chat.updateLanguage(code);
      }, code);
      await expect(frame.locator('html')).toHaveAttribute('lang',code);
      const steps = await modal.locator('[data-role=cache-solution-steps]').textContent();
      variants.add(steps);
      expect.soft(steps.includes(id === 'b' ? 'local<{model}>$&' + 'long'.repeat(26) : unknown)).toBe(true);
      await expect(close).toBeFocused(); await expect(modal).toHaveAccessibleName(await modal.locator('h2').innerText());
      expect.soft(await modal.evaluate(el => el.scrollWidth-el.clientWidth)).toBeLessThanOrEqual(1);
      if (code === 'de' && id === 'b') {
        await close.hover();
        await info.attach('z34-rl1-cache.png',{contentType:'image/png',body:await modal.screenshot({animations:'disabled'})});
      }
    }
    expect.soft(variants.size).toBe(7);
    await close.press(id === 'a' ? 'Escape' : 'Enter'); await expect(modal).not.toBeVisible();
    await expect.soft(trigger).toBeFocused({timeout:1000});
  }
  // close is queued. A later user focus in the same document wins over the old opener.
  const first = frame.locator('[data-id=a] .assistantUsageFooter_07S1Yg button');
  await first.press('Enter');
  await modal.evaluate(el => new Promise(resolve => {
    el.addEventListener('close', () => resolve(), {once:true});
    el.close();
    el.ownerDocument.querySelector('[data-id=b] .assistantUsageFooter_07S1Yg button').focus();
  }));
  await expect(frame.locator('[data-id=b] .assistantUsageFooter_07S1Yg button')).toBeFocused();
  expect(blocked()).toBe(0);
});

test('R-L1 desktop recovery localizes only the fallback and never starts a countdown', async ({page,baseURL}) => {
  await page.clock.install();
  const {frame,blocked} = await mount(page,baseURL,'dialogs');
  const summary = frame.locator('[data-role=task-restore-summary]');
  const dismiss = frame.locator('[data-role=task-restore-dismiss]');
  await page.evaluate(() => window.oldReceive({type:'taskFlow/restorePrompt',canClear:false,canContinue:true}));
  await expect(summary).toContainText('unfinished');
  await page.evaluate(() => window.chat.updateLanguage('de'));
  await expect(summary).toContainText('Arbeitsbereich');
  await page.clock.runFor(12000);
  await expect(frame.locator('[data-role=task-restore-clear]')).toBeDisabled();
  await expect(frame.locator('[data-role=task-restore-continue]')).toHaveText('Fortsetzen');
  await dismiss.press('Enter');
  await page.evaluate(() => {
    window.oldReceive({type:'taskFlow/restorePrompt',summary:'{model} sample',canClear:true,canContinue:false});
    window.chat.updateLanguage('fr');
  });
  await expect(summary).toHaveText('{model} sample');
  await expect(frame.locator('[data-role=task-restore-continue]')).toBeDisabled();
  await dismiss.press('Escape');
  expect(await page.evaluate(() => window.choices)).toEqual(['dismiss','dismiss']); expect(blocked()).toBe(0);
});

test('R-L1 extension keeps original detail names and recovery choice semantics', async ({page,baseURL}) => {
  const {frame,blocked} = await mount(page,baseURL,'missing');
  await page.evaluate(() => {
    window.chat.updateLanguage('zh-cn');
    window.oldReceive({type:'session/init',replace:true,messages:[{id:'row',role:'assistant',createdAt:1,segments:[
      {id:'s',kind:'tool',tool:{name:'Bash',status:'success',input:{description:'sample',timeout:5,run_in_background:true}}},
      {id:'w',kind:'tool',tool:{name:'Write',status:'success',input:{content:'sample'}}},
    ]}]});
  });
  for (const toggle of await frame.locator('.toolSummary_ZUQaOA').all()) await toggle.press('Enter');
  expect(await frame.locator('.toolBodyRowLabel_ZUQaOA').allTextContents()).toEqual(['$','desc','timeout','mode','size','preview']);
  await expect(frame.locator('[data-tool-name=Write]')).toContainText('1 line');
  await page.evaluate(() => window.oldReceive({type:'taskFlow/restorePrompt',summary:'sample'}));
  const clear = frame.locator('[data-role=task-restore-clear]');
  await expect(clear).toHaveText('清除');
  await page.evaluate(() => window.chat.updateLanguage('de'));
  await expect(clear).toHaveText('Löschen'); await clear.press('Enter');
  expect(await page.evaluate(() => window.choices)).toEqual(['clear']); expect(blocked()).toBe(0);
});

test('Z33 retired callbacks, late previews and old subscriptions cannot act on a new view', async ({ page, baseURL }) => {
  const { frame, counts, blocked } = await mount(page, baseURL, 'delayed');
  expect((await counts()).reads).toBe(1);
  const retired = await page.evaluate(async () => {
    const { host, signal } = window.ports[0];
    const { chat } = window;
    const before = chat.ready;
    const same = await chat.switchView('main') && chat.ready === before;
    const opened = await host.resolveChatImage('sample');
    const switched = await chat.switchView('parallel');
    window.finish();
    opened?.open();
    window.oldReceive({ type: 'i18n/update', language: 'de' });
    host.postMessage({ type: 'queue/submit' });
    host.resolveImage('global-web.png');
    const lateResult = await host.resolveChatImage('sample');
    return { same, switched, revoked: signal.aborted, dropped: !lateResult && !!opened };
  });
  expect.soft(retired).toEqual({ same: true, switched: true, revoked: true, dropped: true });
  await expect(frame.locator('html')).toHaveAttribute('lang', 'en');
  await expect(frame.locator('.chat-read-images, [data-id=row]')).toHaveCount(0);
  await page.evaluate(() => { window.chat.unmount(); window.chat.unmount(); });
  await expect(page.locator('iframe')).toHaveCount(0);
  expect(await counts()).toEqual({ ready: 2, disposed: 2, reads: 2, scans: 0, opens: 0, other: 0 });
  expect(blocked()).toBe(0);
});

const cacheModel = 'local<{model}>$&-' + 'long-model-'.repeat(10);
async function cacheHost(page, baseURL, queued) {
  const errors = [];
  page.on('pageerror', error => errors.push(error.name));
  const { frame, blocked } = await mount(page, baseURL, queued ? 'queue' : 'legacy');
  await page.evaluate(({ queued, model }) => {
    const { host } = window.ports[0], receive = window.oldReceive, post = host.postMessage;
    const calls = window.cacheActions = [];
    host.postMessage = message => {
      if (/^(config\/open|user\/|queue\/|models\/|tokenBudget\/)/.test(message.type)) calls.push(message.type);
      post(message);
    };
    const messages = ['first', 'second'].map(id => ({ id, role: 'assistant', createdAt: 1, segments: [
      { kind: 'text', id: 'text', text: id },
      { kind: 'usage', id: 'usage', native: true, usage: { model: id === 'first' ? undefined : model,
        inputTokens: 15, outputTokens: 4, cacheReadInputTokens: 1, cacheCreationInputTokens: 0 } },
    ] }));
    receive({ type: 'session/init', replace: true, messages });
    const currentNormal = { providerId: 'local', providerName: 'Local', modelId: 'normal', displayName: 'Selected' };
    receive({ type: 'models/snapshot', normalModels: [currentNormal], currentNormal,
      taskFlowModels: [], compactionModels: [], currentTaskFlow: null, currentCompaction: null });
    if (queued) {
      receive({ type: 'execution/input', enabled: true, submissionPending: false });
      receive({ type: 'queue/snapshot', snapshot: { queueId: 'local', generation: 3, paused: null, version: 2, canManage: true,
        items: [{ itemId: 'one', revision: 1, sequence: 1, state: 'running', text: 'run', executionId: 'run', attachments: [] }] } });
    }
    receive({ type: 'tokenBudget/usage', used: 5000, limit: 20000, source: 'api', threshold: 18000, available: true, canCompact: false });
    receive({ type: 'chat/running', running: true });
  }, { queued, model: cacheModel });
  const role = name => frame.locator(`[data-role=${name}]`);
  const trigger = id => frame.locator(`[data-id=${id}] [data-segment-id=usage] button`);
  const modal = role('cache-solution-dialog'), close = role('cache-solution-close'), settings = role('cache-solution-settings');
  const input = role('composer'), send = role('send'), stop = frame.locator('[data-queue-action=stop]');
  await expect(send).toBeVisible(); await expect(input).toBeEditable();
  await input.fill('first\nsecond'); await input.evaluate(el => el.setSelectionRange(1, 7, 'backward'));
  await expect(send).toBeEnabled(); await expect(stop).toHaveCount(Number(queued));
  await expect(role('composer-normal-chip-name')).toHaveText('Selected');
  await expect(role('token-meter')).toContainText('25.0%');
  const state = () => frame.locator('html').evaluate(el => {
    const get = role => el.querySelector(`[data-role=${role}]`), send = get('send'), input = get('composer');
    const meter = get('token-meter'), compact = get('token-meter-compact');
    return { title: send.title, label: send.getAttribute('aria-label'), symbol: send.textContent, mode: send.dataset.mode,
      meter: meter.textContent, meterTitle: meter.title, meterLabel: meter.getAttribute('aria-label'),
      locked: get('token-meter-wrap').classList.contains('is-disabled'), compact: compact.textContent,
      disabled: [send, input, get('attach-file'), compact].map(node => node.disabled),
      draft: input.value === 'first\nsecond' && input.selectionStart === 1 && input.selectionEnd === 7,
      model: get('composer-normal-chip-name').textContent, modelHint: get('composer-normal-chip').title };
  });
  const verify = async expected => {
    expect(await page.evaluate(() => window.cacheActions)).toEqual(expected);
    expect(errors).toEqual([]); expect(blocked()).toBe(0);
  };
  return { frame, role, trigger, modal, close, settings, send, state, verify };
}

for (const queued of [true, false]) for (const compacting of [false, true]) {
  test(`Z46 ${queued ? 'queue' : 'non-queue'} ${compacting ? 'compacting' : 'running'} cache help isolates outside controls`, async ({page, baseURL}) => {
    const { trigger, modal, close, settings, send, state, verify } = await cacheHost(page, baseURL, queued);
    if (compacting) await page.evaluate(() => window.oldReceive({ type: 'compaction/started' }));
    const before = await state(), label = queued ? 'Send message' : 'Stop current response';
    expect(before).toMatchObject({ title: compacting ? 'Compacting context…' : label, label,
      mode: queued ? 'send' : 'stop', symbol: queued ? '↑' : '■', locked: true,
      compact: 'Compact conversation', disabled: [compacting, compacting, compacting, queued], draft: true, model: 'Selected' });
    if (compacting) expect(before).toMatchObject({ meter: 'Compacting context…', meterTitle: 'Native summary; continues in the same session' });
    const opener = trigger('second');
    await opener.hover();
    // Check writes as well as values: a global rewrite can replace a dynamic title with identical text.
    await modal.evaluate(dialog => {
      const doc = dialog.ownerDocument, observer = new MutationObserver(collect);
      let count = 0;
      function collect(records) { count += records.filter(r => !dialog.contains(r.target)).length; }
      for (const el of doc.querySelectorAll('[data-i18n], [data-i18n-placeholder], [data-i18n-title], [data-i18n-aria-label]')) {
        observer.observe(el, { childList: true, attributeFilter: ['title', 'placeholder', 'aria-label'] });
      }
      dialog.outsideWrites = () => { collect(observer.takeRecords()); observer.disconnect(); return count; };
    });
    await opener.press('Enter'); await expect(close).toBeFocused();
    const writes = await modal.evaluate(dialog => dialog.outsideWrites());
    const after = await state();
    console.log('Z46:' + JSON.stringify({ queued, compacting, writes, changed: Object.keys(before).filter(k => JSON.stringify(before[k]) !== JSON.stringify(after[k])) }));
    expect.soft(after).toEqual(before); expect.soft(writes).toBe(0);
    await expect(settings).toHaveText(queued ? 'Open settings' : 'Open extension settings');
    await settings.hover(); await settings.press('Enter'); await expect(opener).toBeFocused();
    await expect(modal).not.toBeVisible(); expect.soft(await state()).toEqual(before);
    await verify(['config/open']);
    if (compacting) await page.evaluate(() => window.oldReceive({ type: 'compaction/finished' }));
    await expect(send).toBeEnabled(); await expect(send).toHaveAttribute('title', label);
    if (!queued) { await send.press('Enter'); await verify(['config/open', 'user/cancel']); }
  });
}

const cacheCopy = {
  'zh-cn': ['提高提示缓存命中率', '正在压缩上下文…', '发送消息', '停止当前响应', '压缩对话'],
  'zh-tw': ['提高提示快取命中率', '正在壓縮上下文…', '傳送訊息', '停止目前回應', '壓縮對話'],
  en: ['Improve prompt cache hits', 'Compacting context…', 'Send message', 'Stop current response', 'Compact conversation'],
  ja: ['プロンプトキャッシュのヒット率を改善', 'コンテキストを圧縮中…', 'メッセージを送信', '現在の応答を停止', '会話を圧縮'],
  ko: ['프롬프트 캐시 적중률 개선', '컨텍스트 압축 중…', '메시지 보내기', '현재 응답 중지', '대화 압축'],
  fr: ['Améliorer le taux de cache', 'Compactage du contexte…', 'Envoyer le message', 'Arrêter la réponse actuelle', 'Compacter la conversation'],
  de: ['Prompt-Cache-Trefferquote verbessern', 'Kontext wird komprimiert…', 'Nachricht senden', 'Aktuelle Antwort stoppen', 'Konversation komprimieren'],
};

for (const queued of [true, false]) for (const [code, [heading, working, send, stop, compact]] of Object.entries(cacheCopy)) {
  test(`Z46 ${queued ? 'queue' : 'non-queue'} cache locale and layout ${code}`, async ({page, baseURL}, info) => {
    const { frame, role, trigger, modal, close, settings, state, verify } = await cacheHost(page, baseURL, queued);
    const opener = trigger('second');
    if (code === 'en') await page.evaluate(() => window.chat.updateLanguage('fr'));
    await page.evaluate(() => window.oldReceive({ type: 'compaction/started' }));
    // Opening must localize even stale dialog text without waiting for a language change.
    const original = await modal.evaluate(el => Array.from(el.querySelectorAll('[data-i18n]'), n => {
      const value = n.textContent; n.textContent = 'stale'; return value;
    }));
    await opener.hover(); await opener.press('Space'); await expect(close).toBeFocused();
    const copy = () => modal.locator('[data-i18n]').allTextContents();
    expect(await copy()).toEqual(original);
    const steps = role('cache-solution-steps');
    await expect(steps).toContainText(cacheModel);
    const initialText = await steps.textContent();
    await page.evaluate(code => window.chat.updateLanguage(code), code);
    await expect(frame.locator('html')).toHaveAttribute('lang', code);
    await expect(close).toBeFocused(); await expect(modal).toHaveAccessibleName(heading);
    await expect(steps).toContainText(cacheModel); expect(await steps.textContent()).not.toEqual(initialText);
    expect(await steps.locator('*').count()).toBe(0);
    const updated = await copy();
    expect(updated.length).toBe(5); expect(updated.every((text,i) => text && text !== original[i])).toBe(true);
    expect(await state()).toMatchObject({ title: working, label: queued ? send : stop, compact, meter: working,
      disabled: [true, true, true, queued], locked: true, draft: true, model: 'Selected', modelHint: 'Selected — local/normal' });
    for (const width of [320, 760]) for (const theme of ['light','dark']) {
      await page.evaluate(({ width, theme }) => {
        document.querySelector('main').style.width = `${width}px`;
        window.chat.updateTheme(theme);
      }, {width, theme});
      await expect(frame.locator('html')).toHaveAttribute('data-theme', theme);
      await expect.poll(() => frame.locator('[data-chat-view]').evaluate(el => el.clientWidth)).toBe(width);
      await settings.hover(); await expect(settings).toBeInViewport({ ratio: 1 });
      await close.hover(); await expect(close).toBeInViewport({ ratio: 1 }); await expect(close).toBeFocused();
      const metrics = await modal.evaluate(el => {
        const doc = el.ownerDocument, body = el.querySelector('.task-restore__body'), content = el.querySelector('.cache-solution-dialog__content');
        const view = doc.querySelector('[data-chat-view]');
        const heading = body.querySelector('h2'), footer = body.querySelector('footer'), primary = footer.querySelector('button');
        const nodes = [doc.documentElement, el, body, heading, content, ...content.children, footer];
        // The non-queue host keeps a hidden, positioned meter popover in the layout. Check that
        // any extra internal width belongs to it, never to the page, dialog or visible controls.
        const popover = view.querySelector('[data-role=token-meter-popover]');
        const hiddenWidth = popover.getAttribute('aria-hidden') === 'true' && getComputedStyle(popover).visibility === 'hidden'
          ? Math.max(0, Math.round(popover.getBoundingClientRect().right - view.getBoundingClientRect().right)) : 0;
        const visible = [el, ...view.querySelectorAll('[data-role=send], [data-role=token-meter], [data-role=composer], dialog[open] button')];
        const overflow = Math.max(...nodes.map(n => n.scrollWidth - n.clientWidth),
          ...visible.map(n => Math.max(-n.getBoundingClientRect().left, n.getBoundingClientRect().right - doc.documentElement.clientWidth)));
        return { overflow, internal: view.scrollWidth - view.clientWidth, hiddenWidth, width: el.offsetWidth,
          fonts: [heading,content,primary].map(n => getComputedStyle(n).fontSize),
          border: [el,primary].map(n => getComputedStyle(n).borderWidth), padding: [body,content,primary].map(n => getComputedStyle(n).padding),
          gap: getComputedStyle(body).gap, aligned: Math.round(footer.getBoundingClientRect().right - primary.getBoundingClientRect().right),
          height: primary.offsetHeight, wrapped: content.firstElementChild.clientHeight > parseFloat(getComputedStyle(content).lineHeight) };
      });
      expect.soft(metrics.overflow, `${code} ${width} ${theme}`).toBeLessThanOrEqual(1);
      expect.soft(metrics.internal).toBeLessThanOrEqual(queued ? 1 : metrics.hiddenWidth + 1);
      expect.soft(metrics).toMatchObject({ aligned: 0, height: 30, wrapped: true, border: ['1px','1px'] });
      if ((code === 'de' && width === 320 && theme === 'light') || (code === 'zh-cn' && width === 760 && theme === 'dark')) {
        console.log('Z46-layout:' + JSON.stringify({queued, container: width, ...metrics}));
        await modal.screenshot({ path: info.outputPath(`cache-${width}.png`), animations: 'disabled' });
      }
    }
    await close.press('Escape'); await expect(opener).toBeFocused(); await expect(modal).not.toBeVisible();
    // Both replies use segment 'usage'. Reopening the other one must not retain the long model.
    await trigger('first').press('Enter'); await expect(close).toBeFocused();
    await expect(steps).toContainText(cacheFallback[code]);
    await expect(steps).not.toContainText(cacheModel);
    await close.press('Enter'); await expect(trigger('first')).toBeFocused();
    await verify([]);
  });
}

test('Z46 closing after locale replay yields to a newer focus outside the frame', async ({page,baseURL}) => {
  const { trigger, modal, close, verify } = await cacheHost(page, baseURL, true);
  await trigger('second').press('Enter'); await expect(close).toBeFocused();
  await page.evaluate(() => window.chat.updateLanguage('ja'));
  await modal.evaluate(el => new Promise(resolve => {
    const outer = el.ownerDocument.defaultView.parent.document;
    const target = outer.body.appendChild(outer.createElement('button'));
    target.id = 'new-focus'; target.textContent = 'Settings';
    el.addEventListener('close', () => resolve(), { once: true });
    el.close(); target.focus();
  }));
  await expect(page.locator('#new-focus')).toBeFocused(); await verify([]);
});

test('Z58 non-queue patches suppress partial targets, not the following line', async ({page, baseURL}) => {
  const {frame, blocked, counts} = await mount(page, baseURL, 'legacy');
  const url = 'https://docs.invalid/a_(b)?one=1&two=2';
  const errors = [];
  page.on('pageerror', error => errors.push(error.name));
  await page.evaluate(() => {
    const host = window.ports[0].host;
    const actions = window.inlineActions = { files:0, web:0, copies:0, previews:0 };
    const post = host.postMessage;
    host.postMessage = m => {
      if (m.type === 'file/open') actions.files++;
      if (m.type === 'clipboard/write') actions.copies++;
      if (m.type === 'imageGeneration/imageOpen') actions.previews++;
      post(m);
    };
    document.querySelector('iframe').contentWindow.addEventListener('click', e => {
      if (e.target.closest?.('a[href]')) { actions.web++; e.preventDefault(); }
    });
    window.oldReceive({type:'message/append', message:{id:'patch',role:'assistant',pending:true,segments:[]}});
  });
  const patch = (text, pending) => page.evaluate(({text, pending}) => window.oldReceive({type:'message/patch',
    id:'patch',pending,segments:[{id:'body',kind:'text',text}]}),{text,pending});
  const root = frame.locator('[data-id=patch] [data-segment-id=body]');
  const prefix = `\\![Guide](`;
  for (const suffix of ['', url.slice(0,22), url]) {
    await patch(prefix + suffix, true);
    await expect(root.locator('a, img, button, [role=link]')).toHaveCount(0);
    expect(await root.textContent() === prefix + suffix).toBe(true);
  }
  await patch(`${prefix}${url})\n\\![open](${url}\n[Next](${url})`, false);
  const links = root.locator('a');
  expect(await links.allTextContents()).toEqual(['Guide','Next']);
  expect(await links.evaluateAll((nodes,v) => nodes.every(n=>n.getAttribute('href') === v),url)).toBe(true);
  await root.locator('p').nth(1).click();
  expect(await page.evaluate(() => window.inlineActions)).toEqual({files:0,web:0,copies:0,previews:0});
  await links.first().press('Enter');
  expect(await page.evaluate(() => window.inlineActions)).toEqual({files:0,web:1,copies:0,previews:0});
  expect(await counts()).toMatchObject({opens:0, other:0});
  expect(errors).toEqual([]); expect(blocked()).toBe(0);
});

for (const language of Object.keys(cacheFallback)) test(`Z58 non-queue inline layout ${language}`, async ({page, baseURL}, info) => {
  const errors = [];
  page.on('pageerror', error => errors.push(error.name));
  const { frame, counts, blocked } = await mount(page, baseURL, 'legacy');
  await page.evaluate(({ language, segments }) => {
    window.chat.updateLanguage(language);
    window.oldReceive({ type:'session/init', replace:true, messages:[{id:'sample', role:'assistant', createdAt:1, segments}] });
    // As in readingPane, finish the host's history/draft handoff before moving the pointer.
    window.chat.restoreDraft(window.chat.captureDraft());
  }, {language, segments:linkSample});
  await linkLayout(frame, language, info, (width, theme) => page.evaluate(({width, theme}) => {
    document.querySelector('main').style.width = `${width}px`;
    window.chat.updateTheme(theme);
  }, {width, theme}));
  expect((await counts()).other).toBe(0);
  expect(errors).toEqual([]); expect(blocked()).toBe(0);
});

for (const queued of [true,false]) {
  const mode = queued ? 'queue' : 'non-queue';
  test(`Z59 ${mode} initial English, fallback and fresh document`, async ({page,baseURL}) => {
    const {frame,counts,blocked} = await mount(page,baseURL,queued ? 'queue' : 'legacy');
    const send = frame.locator('[data-role=send]'), input = frame.locator('[data-role=composer]');
    const initial = async () => {
      await expect(frame.locator('html')).toHaveAttribute('lang','en');
      // A saved desktop area hides the toolbar until execution/input is enabled.
      await expect(send).toHaveAttribute('aria-label','Send message');
      if (queued) await expect(send).toBeHidden();
      else await expect(send).toHaveAccessibleName('Send message');
      await expect(send).toHaveAttribute('title','Send message');
      await expect(frame.locator('[data-role=token-meter-compact]')).toHaveText('Compact conversation');
      const bar = frame.locator('[data-role=composer-shortcut-bar]');
      await expect(bar).toHaveCount(1);
      const voice = bar.locator('.composer-remote-voice-hint');
      expect(await voice.evaluate(n=>!!n.title && n.title===n.getAttribute('aria-label'))).toBe(true);
      expect(await bar.locator('[data-i18n=ccTaskFlow]').textContent()).toBe('CC task flow');
      expect(await frame.locator('[data-role=browser-auto-approve-hint]').count()).toBe(0);
    };
    await initial();
    await page.evaluate(queued => {
      if (queued) window.oldReceive({type:'execution/input',enabled:true,submissionPending:false});
      window.oldReceive({type:'chat/running',running:true});
    },queued);
    await expect(send).toBeVisible();
    await expect(send).toHaveAccessibleName(queued?'Send message':'Stop current response');
    await input.fill('first\nsecond'); await input.evaluate(n=>n.setSelectionRange(1,7,'backward'));
    await page.evaluate(() => {
      const saved = window.chat.captureDraft();
      window.chat.updateLanguage('fr'); window.chat.updateLanguage('unsupported');
      window.chat.updateLanguage('unsupported'); window.savedDraft = saved;
    });
    await expect(input).toBeFocused();
    expect.soft(await send.getAttribute('aria-label')).toBe(queued?'Send message':'Stop current response');
    await page.evaluate(async()=>{
      await window.chat.switchView('parallel');
      window.oldReceive({type:'i18n/update',language:'de'});
      window.oldReceive({type:'compaction/started'});
    });
    await initial(); await expect(input).toHaveValue('');
    await page.evaluate(async()=>{
      await window.chat.switchView('main'); window.chat.restoreDraft(window.savedDraft);
    });
    await initial();
    expect(await input.evaluate(n=>n.value==='first\nsecond' && n.selectionStart===1 && n.selectionEnd===7 && n.selectionDirection==='backward' && !n.title)).toBe(true);
    expect(await counts()).toMatchObject({ready:3,disposed:2,other:0}); expect(blocked()).toBe(0);
  });

  test(`Z59 ${mode} replay and compaction preserve one deliberate stop`, async ({page,baseURL},info) => {
    const host = await cacheHost(page,baseURL,queued), v = await localeControls(page,host,queued,cacheModel);
    await v.check('en',cacheCopy.en,false);
    await v.replay('en','running'); await expect(v.input).toBeFocused();
    await v.check('en',cacheCopy.en,false);
    await v.stop.hover(); await v.stop.focus();
    await v.shell.screenshot({path:info.outputPath('running.png'),animations:'disabled'});
    await v.language('fr'); await expect(v.stop).toBeFocused(); await v.check('fr',cacheCopy.fr,false);
    await v.language('en'); await v.receive({type:'compaction/started'});
    await v.replay('en','busy'); await v.check('en',cacheCopy.en,true);
    await v.language('fr'); await v.check('fr',cacheCopy.fr,true);
    await v.replay('fr','translated'); await v.check('fr',cacheCopy.fr,true);
    await v.receive({type:'compaction/finished'});
    await v.check('fr',cacheCopy.fr,false);
    await v.verify(); await v.stop.press('Enter'); await v.verify(['user/cancel']);
    await v.receive({type:'chat/running',running:false});
    expect(await v.state()).toMatchObject({selected:true,mode:'send',symbol:'↑',title:cacheCopy.fr[2],aria:cacheCopy.fr[2],locked:false});
    await v.verify(['user/cancel']);
  });

  test(`Z59 ${mode} replay preserves focused recovery and its pending decision`, async ({page,baseURL}) => {
    const host = await cacheHost(page,baseURL,queued), v = await localeControls(page,host,queued,cacheModel);
    await v.receive({type:'chat/running',running:false});
    await v.receive({type:'request/recovery',state:{state:'exhausted',attemptsUsed:5,generation:1,cycle:1,
      turnId:'turn',sessionId:'fixture',cliInstanceId:'child'}});
    const retry = host.frame.locator('#requestRecoveryStatus button');
    await retry.focus(); await expect(retry).toBeFocused();
    const sameFocus = () => retry.evaluate(n => n.ownerDocument.activeElement === n);
    await v.language('en'); const replay = await sameFocus();
    await retry.focus(); await v.language('fr'); const switched = await sameFocus();
    await expect(retry).toHaveText('Réessayer'); await v.verify();
    // One explicit operation to the isolated port. No retry engine is connected.
    await retry.press('Enter'); await expect(retry).toBeDisabled();
    await v.language('fr'); const held = await retry.isDisabled();
    await v.language('de'); const heldAfterSwitch = await retry.isDisabled();
    await expect(retry).toHaveText('Erneut versuchen');
    expect.soft({replay,switched,held,heldAfterSwitch}).toEqual({replay:true,switched:true,held:true,heldAfterSwitch:true});
    await v.receive({type:'request/recovery',state:{state:'non_retryable',attemptsUsed:1,generation:2,cycle:2,
      turnId:'other',sessionId:'fixture',cliInstanceId:'child'}});
    await expect(retry).toBeEnabled();
    expect(await page.evaluate(()=>window.localeActions)).toEqual(['request/retry']);
    await v.receive({type:'request/recovery',state:null}); await expect(retry).toHaveCount(0);
    await host.verify([]);
  });

  test(`Z59 ${mode} a newer notice survives compact completion`, async ({page,baseURL}) => {
    const host = await cacheHost(page,baseURL,queued), v = await localeControls(page,host,queued,cacheModel);
    await v.receive({type:'compaction/started'});
    await v.receive({type:'toast',level:'warn',text:'other'});
    await v.language('fr');
    await expect(v.meter).toHaveAccessibleName(cacheCopy.fr[1]);
    await expect(host.send).toHaveAccessibleName(queued?cacheCopy.fr[2]:cacheCopy.fr[3]);
    await v.receive({type:'compaction/finished'});
    await expect(host.role('chat-toast')).toHaveText('other');
    await expect(host.role('chat-toast')).toHaveAttribute('aria-hidden','false');
    await v.receive({type:'compaction/started'});
    await v.receive({type:'execution/settled',compacting:true});
    await v.check('fr',cacheCopy.fr,false);
    await expect(host.role('chat-toast')).toHaveAttribute('aria-hidden','true');
    await v.verify();
  });

  test(`Z59 ${mode} live meter during compaction and empty reset`, async ({page,baseURL}) => {
    const host = await cacheHost(page,baseURL,queued), v = await localeControls(page,host,queued,cacheModel);
    const toast = host.role('chat-toast');
    await v.receive({type:'compaction/started'});
    await v.language('fr');
    const checkBusy = async stage => {
      const s = await v.state();
      const status = {stage,queued, title:s.inputHint===cacheCopy.fr[1], meter:s.meter===cacheCopy.fr[1],
        name:s.meterName===cacheCopy.fr[1], toast:await toast.textContent()===cacheCopy.fr[1]};
      console.log('Z59:'+JSON.stringify(status));
      expect.soft(status).toMatchObject({title:true,meter:true,name:true,toast:true});
    };
    await checkBusy('translated');
    await v.receive({type:'autoCompact/current',enabled:true});
    await checkBusy('policy');
    await v.receive({type:'tokenBudget/usage', used:6000, limit:20000, source:'api', threshold:18000, available:true, canCompact:false});
    await checkBusy('usage');
    await v.receive({type:'compaction/finished'});
    const done = await v.state();
    expect.soft(await toast.getAttribute('aria-hidden')).toBe('true');
    expect.soft(done.meter).toContain(queued?'25.0%':'30.0%');
    expect.soft(done.meterName).toContain(queued?'25.0%':'30.0%');
    await v.receive({type:'tokenBudget/usage', used:0,limit:0,available:false,canCompact:false});
    await v.receive({type:'compaction/started'});
    await v.receive({type:'compaction/failed',error:'fixture'});
    const empty = await v.state();
    console.log('Z59:'+JSON.stringify({queued,empty:empty.hidden,cleared:!empty.inputHint,stale:empty.meter===cacheCopy.fr[1]}));
    expect.soft(empty).toMatchObject({hidden:true, inputHint:'', selected:true, compacting:false});
    expect.soft(empty.meter).not.toBe(cacheCopy.fr[1]);
    expect(await toast.getAttribute('data-level')).toBe('error');
    await v.verify();
  });

  for (const [code, words] of Object.entries(cacheCopy)) test(`Z59 ${mode} localized controls ${code}`, async ({page,baseURL},info) => {
    const host = await cacheHost(page,baseURL,queued), v = await localeControls(page,host,queued,cacheModel);
    if (code==='en') await v.language('de');
    await v.receive({type:'compaction/started'});
    await v.language(code); await v.check(code,words,true);
    const opener = host.trigger('second');
    await opener.hover(); await opener.press('Enter'); await expect(host.close).toBeFocused();
    await v.replay(code,'dialog'); await expect(host.close).toBeFocused();
    await expect(host.modal).toHaveAccessibleName(words[0]);
    await expect(host.role('cache-solution-steps')).toContainText(cacheModel);
    await host.close.press('Escape'); await expect(opener).toBeFocused();
    await v.check(code,words,true);
    await composerLayout(page,host,v,queued,code,info);
    await v.receive({type:'compaction/finished'});
    await v.check(code,words,false); await v.verify();
  });
}

// Only the extension sidebar has an existing browser capability signal. This local
// adapter observes messages; it never connects to an editor or changes permissions.
test('Z59 supported sidebar confirmation stays local on cancel', async ({page,baseURL},info) => {
  const {frame,blocked} = await mount(page,baseURL,'absent');
  await page.evaluate(async () => {
    const {mountChat} = await import('/packages/chat-ui/index.js');
    const {vscodeAdapter} = await import('/packages/chat-ui/adapters/vscode.js');
    const calls = window.dialogActions = [];
    window.acquireVsCodeApi = () => ({getState(){},setState(){},postMessage(m){ calls.push(m.type); }});
    window.chat = mountChat(document.querySelector('main'),{adapter:vscodeAdapter(),view:'main',page:'/chat/index.html'});
    await window.chat.ready;
    const deliver = window.deliverSidebar = message => window.dispatchEvent(new MessageEvent('message',{data:{type:'from-extension',message}}));
    const currentNormal={providerId:'local',modelId:'normal',displayName:'Selected'};
    deliver({type:'models/snapshot',currentNormal,normalModels:[currentNormal]});
    calls.length=0;
  });
  const hint = frame.locator('[data-role=browser-auto-approve-hint]');
  const dialog = frame.locator('[data-role=browser-auto-approve-confirm]');
  const cancel = frame.locator('[data-role=browser-auto-approve-cancel]');
  const chip = frame.locator('[data-role=composer-normal-chip]');
  await expect(hint).toHaveCount(0);
  await page.evaluate(()=>window.deliverSidebar({type:'browser/autoApproveState',supported:true,enabled:false}));
  await expect(hint).toBeVisible(); await expect(chip).toHaveAttribute('title','Selected — local/normal');
  for (const key of ['Escape','Enter']) {
    await hint.hover(); await hint.press('Enter'); await expect(dialog).toBeVisible();
    await expect(cancel).toBeFocused(); await expect(dialog.locator('h2')).toHaveText('Skip browser confirmation?');
    if (key==='Escape') await dialog.screenshot({path:info.outputPath('confirm.png'),animations:'disabled'});
    await cancel.press(key); await expect(dialog).not.toBeVisible(); await expect(hint).toBeFocused();
    expect.soft(await chip.getAttribute('title')).toBe('Selected — local/normal');
  }
  expect(await page.evaluate(()=>window.dialogActions)).toEqual([]); expect(blocked()).toBe(0);
});

test('Z68 non-queue raw, edit cancellation and history preserve original text and no hidden actions',async({page,baseURL})=>{
  const {frame,counts,blocked}=await mount(page,baseURL,'legacy');
  const errors=[];page.on('pageerror',e=>errors.push(e.name));
  await page.evaluate(rows=>{
    const host=window.ports[0].host,post=host.postMessage;
    const actions=window.tickActions={web:0,files:0,preview:0};
    host.postMessage=m=>{if(m.type==='file/open')actions.files++;if(m.type==='imageGeneration/imageOpen')actions.preview++;post(m);};
    document.querySelector('iframe').contentWindow.addEventListener('click',e=>{
      if(e.target.closest?.('a[href]')){actions.web++;e.preventDefault();}
    });
    window.oldReceive({type:'message/append',message:{id:'sample-user',role:'user',text:rows.join('\n'),segments:[]}});
  },userRows);
  const root=frame.locator('[data-id=sample-user]'),user=root.locator('.userMessage_07S1Yg');
  const countsBefore=await userReport(user,userRows,expectedUser,'legacy-raw');
  await root.hover();await root.locator('.userMessageActions_07S1Yg .userMessageActionBtn_07S1Yg').press('Enter');
  const editor=root.locator('textarea');await expect(editor).toBeFocused();await expect(editor).toHaveValue(userRows.join('\n'));
  await editor.fill('draft\nchanged');await editor.press('Escape');await expect(editor).toHaveCount(0);
  await userReport(user,userRows,expectedUser,'legacy-cancel');
  if(!countsBefore.bad.length)await user.locator('a').nth(1).press('Enter');
  await page.evaluate(rows=>{
    window.oldReceive({type:'session/init',replace:true,messages:[{id:'sample-user',role:'user',segments:[{id:'body',kind:'text',text:rows.join('\n')}]}]});
    window.chat.restoreDraft(window.chat.captureDraft());
  },literalRows);
  await userReport(user,literalRows,literalRows.map(()=>[]),'legacy-hidden');await user.click();
  expect(await page.evaluate(()=>window.tickActions)).toEqual({web:Number(!countsBefore.bad.length),files:0,preview:0});
  expect((await counts()).other).toBe(0);expect(blocked()).toBe(0);expect(errors).toEqual([]);
});

for(const language of Object.keys(cacheFallback))test(`Z68 non-queue tick layout ${language}`,async({page,baseURL},info)=>{
  layoutStage(info,'setup');
  const errors=[];page.on('pageerror',e=>errors.push(e.name));
  const {frame,counts,blocked}=await mount(page,baseURL,'legacy');
  layoutStage(info,'history');
  await page.evaluate(({language,segments,text})=>{
    window.chat.updateLanguage(language);
    window.oldReceive({type:'session/init',replace:true,messages:[{id:'sample-user',role:'user',createdAt:1,text,segments:[]},
      {id:'sample',role:'assistant',createdAt:2,segments}]});
    window.chat.restoreDraft(window.chat.captureDraft());
  },{language,segments:layoutSegments,text:layoutUser});
  await tickLayout(frame,language,info,(width,theme)=>page.evaluate(({width,theme})=>{
    document.querySelector('main').style.width=`${width}px`;window.chat.updateTheme(theme);
  },{width,theme}));
  layoutStage(info,'isolation');
  expect((await counts()).other).toBe(0);expect(blocked()).toBe(0);expect(errors).toEqual([]);
});

async function examplePort(page,baseURL) {
  const errors=[];page.on('pageerror',e=>errors.push(e.name));
  const {frame,blocked,counts}=await mount(page,baseURL,'legacy');
  await page.evaluate(expected=>{
    const host=window.ports[0].host,post=host.postMessage;
    const actions=window.exampleActions={web:0,files:0,exact:0,copies:0,preview:0};
    host.postMessage=m=>{
      if(m.type==='clipboard/write') {
        if(m.text===expected)actions.copies++;
        window.oldReceive({type:'clipboard/result',requestId:m.requestId,ok:m.text===expected});
      }
      if(m.type==='file/open') {
        actions.files++;
        if(m.markdown && m.path==='docs/notes.md' && m.line===2 && m.endLine===4)actions.exact++;
      }
      if(m.type==='imageGeneration/imageOpen')actions.preview++;
      post(m);
    };
    document.querySelector('iframe').contentWindow.addEventListener('click',e=>{
      if(e.target.closest?.('a[href]')){actions.web++;e.preventDefault();}
    });
  },copyExample);
  return {frame,receive:message=>page.evaluate(m=>window.oldReceive(m),message),
    async verify(web=0,copies=0,files=0){
      expect(await page.evaluate(()=>window.exampleActions)).toEqual({web,copies,files,exact:files,preview:0});
      expect(await counts()).toMatchObject({other:copies,opens:0});
      expect(errors).toEqual([]);expect(blocked()).toBe(0);
    }};
}

test('S-2 non-queue file continuations cannot end inside another literal',async({page,baseURL})=>{
  const {frame,receive,verify}=await examplePort(page,baseURL);
  await receive({type:'message/append',message:{id:'user',role:'user',text:boundaryText,segments:[]}});
  await page.evaluate(()=>{document.querySelector('main').style.width='320px';});
  await expect.poll(()=>frame.locator('[data-chat-view]').evaluate(el=>el.clientWidth)).toBe(320);
  await checkLiteralBoundaries(frame.locator('[data-id=user] .userMessage_07S1Yg'),'legacy');
  await verify(1);
});

test('Z70 non-queue plain examples on append, history and edit cancellation',async({page,baseURL})=>{
  const {frame,receive,verify}=await examplePort(page,baseURL);
  const text=exampleRows.join('\n');
  await receive({type:'message/append',message:{id:'user',role:'user',text,segments:[]}});
  const root=frame.locator('[data-id=user]'),user=root.locator('.userMessage_07S1Yg');
  await checkExamples(user,'legacy-raw');
  await root.hover();await root.locator('.userMessageActions_07S1Yg .userMessageActionBtn_07S1Yg').press('Enter');
  const edit=root.locator('textarea');await expect(edit).toBeFocused();await expect(edit).toHaveValue(text);
  await edit.fill('new draft');await edit.press('Escape');await expect(edit).toHaveCount(0);
  await checkExamples(user,'legacy-cancel');
  await receive({type:'session/init',replace:true,messages:[{id:'user',role:'user',segments:[{kind:'text',id:'body',text}]}]});
  await checkExamples(user,'legacy-history');await verify();
});

test('Z70 non-queue literal copy, right quote stream and expanded file action',async({page,baseURL})=>{
  const {frame,receive,verify}=await examplePort(page,baseURL);
  await receive({type:'session/init',replace:true,messages:[{id:'user',role:'user',text:copyExample,segments:[]}]});
  const user=frame.locator('[data-id=user] .userMessage_07S1Yg');
  await selectExample(user);await verify(0,1);
  await page.evaluate(()=>window.chat.updateLanguage('ja'));
  await expect(frame.locator('html')).toHaveAttribute('lang','ja');
  const facts=await userReport(user,[copyExample],[[address]],'legacy-selection');
  if(!facts.bad.length)await user.locator('a').press('Enter');
  await receive({type:'message/append',message:{id:'sample',role:'assistant',pending:true,segments:[]}});
  const body=frame.locator('[data-id=sample] [data-segment-id=body]');
  await receive({type:'message/patch',id:'sample',pending:true,segments:[{id:'body',kind:'text',text:partial}]});
  await checkProse(body,false);
  const segments=[{id:'body',kind:'text',text:complete},
    {id:'read',kind:'tool',tool:{name:'Read',status:'success',input:{file_path:'sample'},resultText:complete}}];
  await receive({type:'message/patch',id:'sample',pending:false,segments});await checkProse(body,true);
  const toggle=frame.locator('.toolSummary_ZUQaOA');await toggle.hover();await toggle.press('Space');
  const result=frame.locator('.toolResultMarkdown_ZUQaOA');await checkProse(result,true);
  await result.locator('[role=link]').press('Enter');await toggle.press('Enter');await expect(toggle).toBeFocused();
  await receive({type:'session/init',replace:true,messages:[{id:'sample',role:'assistant',segments}]});
  await checkProse(body,true);await verify(Number(!facts.bad.length),1,1);
});

for(const language of Object.keys(cacheFallback))test(`Z70 non-queue examples layout ${language}`,async({page,baseURL},info)=>{
  layoutStage(info,'setup');
  const {frame,receive,verify}=await examplePort(page,baseURL);
  layoutStage(info,'history');
  await page.evaluate(code=>window.chat.updateLanguage(code),language);
  await receive({type:'session/init',replace:true,messages:[{id:'sample-user',role:'user',createdAt:1,text:exampleUser,segments:[]},
    {id:'sample',role:'assistant',createdAt:2,segments:exampleSegments}]});
  await page.evaluate(()=>window.chat.restoreDraft(window.chat.captureDraft()));
  await tickLayout(frame,language,info,(width,theme)=>page.evaluate(({width,theme})=>{
    document.querySelector('main').style.width=`${width}px`;window.chat.updateTheme(theme);
  },{width,theme}),true);
  layoutStage(info,'draft',320,'dark');
  await page.evaluate(()=>{document.querySelector('main').style.width='320px';});
  await expect.poll(()=>frame.locator('[data-chat-view]').evaluate(el=>el.clientWidth)).toBe(320);
  await checkExampleDraft(frame,receive);
  layoutStage(info,'isolation');await verify();
});

for (const queued of [true, false]) {
  test(`Z69 ${queued ? 'queue' : 'non-queue'} replay an unfinished link through compaction`, async ({page, baseURL}, info) => {
    const host = await cacheHost(page, baseURL, queued);
    const view = await localeControls(page, host, queued, cacheModel);
    const url = 'https://docs.invalid/a_(b)?a=1&b=2';
    const id = 'fragment';
    const root = host.frame.locator('[data-id=fragment] [data-segment-id=body]');
    await view.receive({type:'message/append', message:{id, role:'assistant', pending:true, segments:[]}});
    const patch = (suffix, pending) => view.receive({type:'message/patch', id, pending,
      segments:[{id:'body', kind:'text', text:`\\![Guide](${suffix}\n![Rejected](${url})`}]});
    await patch(url.slice(0, -4), true);
    await view.replay('en', 'fragment');
    await expect(root.locator('a, img, button, [role=link]')).toHaveCount(0);
    await view.receive({type:'compaction/started'});
    await patch(url, true);
    await view.language('de'); await view.replay('de', 'compact-fragment');
    await view.check('de', cacheCopy.de, true);
    await expect(root.locator('a, img, button, [role=link]')).toHaveCount(0);
    const opener = host.trigger('second');
    await opener.press('Enter'); await expect(host.close).toBeFocused();
    await expect(host.modal).toHaveAccessibleName(cacheCopy.de[0]);
    await host.modal.screenshot({path:info.outputPath('cache-busy.png'), animations:'disabled'});
    await host.close.press('Escape'); await expect(opener).toBeFocused();
    await patch(url + ')', false);
    await view.receive({type:'compaction/finished'});
    await view.replay('de', 'final'); await view.check('de', cacheCopy.de, false);
    await expect(root.locator('a, img, button, [role=link]')).toHaveCount(1);
    await expect(root.locator('a')).toHaveText('Guide'); await expect(root.locator('a')).toHaveAttribute('href', url);
    await view.verify();
  });
}
