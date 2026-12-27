import { expect, test } from '@playwright/test';
import { fileURLToPath } from 'node:url';
import { verifiedLeadingKeeps, verifiedPhase } from '../../packages/chat-ui/taskEvidence.js';
import samples from '../../packages/chat-protocol/samples.json' with { type: 'json' };

/** Serve the same generated, untransformed static files as the Tauri test bundle. */
async function openProbe(page, width, host) {
  const issues = [];
  page.on('pageerror', error => issues.push(error.message));
  page.on('console', msg => { if (msg.type() === 'error') issues.push(msg.text()); });
  await page.route('**/*', async route => {
    const url = new URL(route.request().url());
    if (url.origin !== 'http://127.0.0.1:1421' || !/^\/[\w.-]+\.(html|js|css)$/.test(url.pathname)) {
      issues.push(url.href);
      return route.abort();
    }
    const path = fileURLToPath(new URL(`../.data/chat-probe${url.pathname}`, import.meta.url));
    return route.fulfill({ path });
  });
  await page.setViewportSize({ width, height: 800 });
  await page.goto(`/index.html?host=${host}`);
  return { chat: page.frameLocator('iframe'), issues };
}

for (const host of ['vscode', 'tauri']) for (const width of [320, 760]) {
  test(`${host}: shared chat mounts, streams and cancels the original run at ${width}px`, async ({ page }) => {
    const { chat, issues } = await openProbe(page, width, host);
    const status = page.locator('output');
    const remount = page.getByRole('button', { name: 'Remount' });
    const patch = page.getByRole('button', { name: 'Next patch' });
    const draft = chat.locator('[data-role=composer]');
    const send = chat.locator('[data-role=send]');
    const stop = chat.locator('[data-queue-action=stop]');
    const first = chat.locator('[data-id="reply-1"] [data-segment-id="body"]');
    await expect(status).toContainText('View 1 · 0 sent · Ready');
    await page.evaluate(() => { window.oldHost = window.probe.ports[0].port.postMessage; });
    for (let view = 2; view <= 5; view++) {
      await remount.click();
      await expect(status).toHaveText(`View ${view} · 0 sent · Ready`);
      await expect(page.locator('iframe')).toHaveCount(1);
      await expect(chat.locator('[data-id=initial]')).toContainText('Offline chat fixture');
      await expect(chat.locator('.chat-header, .session-panel, .top-ad')).toHaveCount(0);
      await expect(chat.locator('[data-role=context-panel]')).toBeHidden();
    }
    await page.evaluate(() => window.oldHost({ type: 'queue/submit', queueId: 'probe-main', text: 'obsolete' }));
    const text = 'Check navigation. '.repeat(10).trim();
    await draft.fill(text);
    await send.hover();
    await send.click();
    await expect(status).toHaveText('View 5 · 1 sent · Running run-1');
    await expect(draft).toHaveValue('');
    await expect(chat.locator('[data-id=user-1]')).toContainText(text);
    await expect(stop).toBeVisible();
    await patch.click();
    await expect(first).toHaveText('First fragment.');
    await remount.click();
    await expect(status).toHaveText('View 6 · 1 sent · Running run-1');
    await expect(first).toHaveText('First fragment.');
    await patch.click();
    await expect(first).toHaveCount(1);
    await expect(first).toHaveText('First fragment. Second fragment.');
    await expect(patch).toBeDisabled();
    await stop.hover();
    await stop.click();
    await expect(status).toHaveText('View 6 · 1 sent · Stopped run-1');
    await expect(stop).toHaveCount(0);
    const trace = await page.evaluate(() => window.probe.trace);
    expect(trace.filter(e => e.type === 'webview/ready').map(e => e.generation)).toEqual([1, 2, 3, 4, 5, 6]);
    expect(trace.filter(e => e.type === 'queue/submit')).toEqual([
      expect.objectContaining({ generation: 5, accepted: true, executionId: 'run-1', text }),
    ]);
    expect(trace.filter(e => e.type === 'message/patch').map(e => e.text)).toEqual([
      'First fragment.', 'First fragment. Second fragment.',
    ]);
    const stops = trace.filter(e => e.type === 'user/cancel');
    expect(stops).toEqual([{ type: 'user/cancel', generation: 6, queueId: 'probe-main', itemId: 'item-1', executionId: 'run-1' }]);
    await draft.fill('Second task');
    await draft.press('Enter');
    await expect(status).toContainText('Running run-2');
    expect(await page.evaluate(target => window.probe.stop(target), stops[0])).toBe(false);
    await page.evaluate(() => window.oldHost({ type: 'user/cancel', queueItemId: 'item-2' }));
    await expect(stop).toBeVisible();
    await patch.click();
    await expect(chat.locator('[data-id=reply-2]')).toContainText('First fragment.');
    expect(await chat.locator('body').evaluate(el => el.scrollWidth <= el.clientWidth + 1)).toBe(true);
    expect(issues).toEqual([]);
  });
}

for (const host of ['vscode', 'tauri']) {
  test(`${host}: presentation updates, A → B → A and final disposal`, async ({ page }) => {
    const { chat, issues } = await openProbe(page, 320, host);
    const intro = chat.locator('[data-id=initial]');
    const input = chat.locator('[data-role=composer]');
    await expect(intro).toContainText('Offline chat fixture');
    await expect(chat.locator('script[src]')).toHaveCount(10);
    await expect(chat.locator('script[src$="taskHistory.js"]')).toHaveCount(1);
    await expect(chat.locator('link[rel=stylesheet]')).toHaveCount(6);
    expect(await input.evaluate(el => {
      const win = el.ownerDocument.defaultView;
      win.initialInput = el;
      return [typeof win.acquireVsCodeApi, el.ownerDocument.styleSheets.length];
    })).toEqual(['undefined', 6]);
    const draft = 'Mehrsprachiger Entwurf mit langem Text. '.repeat(8);
    await input.fill(draft);
    await input.evaluate(el => el.setSelectionRange(2, 14));
    await page.evaluate(() => { probe.chat.updateTheme('light'); probe.chat.updateLanguage('de'); });
    await expect(chat.locator('html')).toHaveAttribute('lang', 'de');
    await expect(chat.locator('html')).toHaveAttribute('data-theme', 'light');
    await expect(input).toHaveValue(draft);
    expect(await input.evaluate(el => [el === el.ownerDocument.defaultView.initialInput,
      el.selectionStart, el.selectionEnd, getComputedStyle(el.ownerDocument.documentElement)
        .getPropertyValue('--vscode-editor-background').trim()])).toEqual([true, 2, 14, '#fff']);
    await page.evaluate(() => probe.chat.switchView('parallel'));
    await expect(intro).toContainText('Parallel chat fixture');
    await expect(input).toHaveValue('');
    await expect(chat.locator('html')).toHaveAttribute('lang', 'de');
    await expect(chat.locator('html')).toHaveAttribute('data-theme', 'light');
    await input.fill('Only for the parallel queue');
    await input.press('Enter');
    await expect(input).toHaveValue('');
    await expect(chat.locator('[data-id=user-1]')).toContainText('Only for the parallel queue');
    await page.evaluate(() => probe.chat.switchView('main'));
    await expect(intro).toContainText('Offline chat fixture');
    await expect(chat.locator('[data-id=user-1]')).toHaveCount(0);
    await page.evaluate(() => {
      probe.ports[0].receive({ type: 'session/init', replace: true, messages: [] });
      probe.chat.updateTheme('dark');
      probe.chat.updateLanguage('fr');
    });
    await expect(intro).toContainText('Offline chat fixture');
    await expect(chat.locator('html')).toHaveAttribute('lang', 'fr');
    expect(await page.evaluate(() => probe.acquired)).toBe(host === 'vscode' ? 1 : 0);
    await page.evaluate(() => { probe.chat.unmount(); probe.chat.unmount(); });
    await expect(page.locator('iframe')).toHaveCount(0);
    if (host === 'tauri') {
      await expect.poll(() => page.evaluate(() => window.__TAURI_INTERNALS__.callbacks.size)).toBe(0);
      const traffic = await page.evaluate(() => probe.traffic);
      const opened = traffic.filter(m => m.command === 'chat_subscribe');
      expect(opened.map(m => m.view)).toEqual(['main', 'parallel', 'main']);
      expect(new Set(opened.map(m => m.subscription)).size).toBe(3);
      expect(traffic.filter(m => m.command === 'chat_unsubscribe').map(m => m.subscription))
        .toEqual(opened.map(m => m.subscription));
      expect(traffic.filter(m => m.type === 'queue/submit').map(m => m.subscription)).toEqual([opened[1].subscription]);
    }
    expect(issues).toEqual([]);
  });
}

/** Deliver identical clipboard/drop data to native fields, without reading the machine clipboard. */
async function transfer(field, type) {
  return field.evaluate((target, type) => {
    const win = target.ownerDocument.defaultView;
    const data = new win.DataTransfer();
    data.items.add(new win.File(['offline'], 'example.png', { type: 'image/png' }));
    const event = new win.Event(type, { bubbles: true, cancelable: true });
    Object.defineProperty(event, type === 'paste' ? 'clipboardData' : 'dataTransfer', { value: data });
    return target.dispatchEvent(event);
  }, type);
}

/** Allow a resize and its subsequent scroll event to run without using fixed sleeps. */
async function settle(page) {
  await page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(() => requestAnimationFrame(resolve)))));
}

for (const host of ['vscode', 'tauri']) {
  test(`${host}: scope survives settings, theme and resizing only the chat pane`, async ({ page }) => {
    const { chat, issues } = await openProbe(page, 760, host);
    const input = chat.locator('textarea[data-role=composer]');
    const list = chat.locator('[data-role=messages]');
    const settings = page.locator('#settings');
    const preview = page.locator('#preview');
    const draft = 'Keep this selection while the preview is open. '.repeat(6);
    await expect(page.locator('output')).toContainText('Ready');
    await page.evaluate(() => {
      const messages = Array.from({ length: 32 }, (_, i) => ({
        id: `row-${i}`, role: 'assistant', createdAt: i + 1,
        segments: [{ id: 'body', kind: 'text', text: `Step ${i + 1}. ` +
          'Check the mobile navigation and leave the desktop menu unchanged. '.repeat(3) }],
      }));
      probe.ports[0].receive({ type: 'session/init', replace: true, messages });
    });
    await input.fill(draft);
    await input.evaluate(el => {
      el.ownerDocument.defaultView.originalInput = el;
      el.setSelectionRange(5, 19, 'backward');
    });
    const marker = chat.locator('[data-id=row-12]');
    await marker.evaluate(el => {
      const list = el.parentElement;
      list.scrollTop += el.getBoundingClientRect().top - list.getBoundingClientRect().top - 6;
    });
    /** Require the original message to stay on the same reading line even after earlier rows wrap. */
    async function retained(width) {
      await settle(page);
      expect(await input.evaluate(el => [el === el.ownerDocument.defaultView.originalInput,
        el.value, el.selectionStart, el.selectionEnd, el.selectionDirection])).toEqual([true, draft, 5, 19, 'backward']);
      expect(await marker.evaluate(el => Math.abs(el.getBoundingClientRect().top - el.parentElement.getBoundingClientRect().top - 6)))
        .toBeLessThanOrEqual(1);
      expect(await list.evaluate(el => [el.ownerDocument.body.clientWidth, el.ownerDocument.body.scrollWidth,
        getComputedStyle(el).paddingLeft])).toEqual([width, width, width === 320 ? '14px' : '20px']);
      expect(await page.evaluate(() => probe.ports.length)).toBe(1);
    }
    await retained(760);
    await page.locator('#theme').click();
    await expect(chat.locator('html')).toHaveAttribute('data-theme', 'light');
    await retained(760);
    await preview.hover();
    await preview.click();
    await expect(page.locator('#site')).toBeVisible();
    await retained(320);
    await settings.click();
    const field = page.locator('#display-name');
    await expect(field).toBeFocused();
    await field.fill('Separate from the chat');
    expect(await transfer(field, 'paste')).toBe(true);
    expect(await transfer(field, 'dragenter')).toBe(true);
    expect(await transfer(field, 'drop')).toBe(true);
    await field.press('Escape');
    await expect(settings).toBeFocused();
    await retained(320);
    await settings.click();
    await field.press('Enter');
    await expect(page.locator('#preferences')).not.toBeVisible();
    await retained(320);
    expect(await transfer(page.locator('#site input'), 'paste')).toBe(true);
    await page.locator('#theme').click();
    await retained(320);
    await preview.click();
    await retained(760);
    await expect(chat.locator('[data-role=context-panel]')).toBeHidden();
    expect(await page.evaluate(() => probe.traffic.filter(m => /^(file\/|queue\/submit|user\/|clipboard\/)/.test(m.type)))).toEqual([]);
    // Positive controls: the same gestures must still work on the intended chat surface.
    expect(await transfer(input, 'paste')).toBe(false);
    expect(await transfer(list, 'dragenter')).toBe(false);
    await expect(chat.locator('[data-role=drop-overlay]')).toHaveAttribute('aria-hidden', 'false');
    expect(await transfer(list, 'drop')).toBe(false);
    await expect(chat.locator('[data-role=drop-overlay]')).toHaveAttribute('aria-hidden', 'true');
    await expect.poll(() => page.evaluate(() => probe.traffic.filter(m => m.type === 'file/uploadBlob').length)).toBe(2);
    expect(issues).toEqual([]);
  });

  test(`${host}: scope contains dialog keyboard and drag events, including short panels`, async ({ page }) => {
    const { chat, issues } = await openProbe(page, 760, host);
    await expect(page.locator('output')).toContainText('Ready');
    await page.locator('#preview').click();
    await page.setViewportSize({ width: 760, height: 450 });
    await page.evaluate(() => probe.chat.updateLanguage('de'));
    const input = chat.locator('textarea[data-role=composer]');
    await input.fill('Lange Nachricht für die mobile Navigation. '.repeat(12));
    const permission = chat.locator('[data-role=permission-mode-select]');
    await permission.press('ArrowDown');
    const menu = chat.locator('[data-chat-layers] .lls-access-menu');
    await expect(menu).toBeVisible();
    await page.keyboard.press('End');
    await expect(menu.locator('button').last()).toBeFocused();
    await page.keyboard.press('Escape');
    await expect(permission).toBeFocused();
    await chat.locator('[data-role=composer-normal-chip]').click();
    const picker = chat.locator('[data-chat-layers] [data-role=model-picker]');
    await expect(picker).toBeVisible();
    expect(await transfer(picker, 'drop')).toBe(true);
    expect(await transfer(picker, 'paste')).toBe(true);
    expect(await picker.evaluate(el => {
      const rect = el.getBoundingClientRect();
      return rect.top >= 0 && rect.bottom <= el.ownerDocument.body.clientHeight && rect.left >= 0 && rect.right <= 320;
    })).toBe(true);
    await picker.locator('[data-role=model-picker-cancel]').click();
    await expect(picker).not.toBeVisible();
    await expect(page.locator('dialog[open]')).toHaveCount(0);
    await expect(chat.locator('[data-role=send]')).toBeInViewport({ ratio: 1 });
    await expect(chat.locator('[data-role=messages]')).toBeInViewport();
    expect(await page.evaluate(() => probe.traffic.filter(m => /^(file\/|queue\/submit|permissionMode\/)/.test(m.type)))).toEqual([]);
    expect(issues).toEqual([]);
  });
}

test('protocol: delayed A receipts, stale patches and edits cannot clear the returned A draft', async ({ page }) => {
  const { chat, issues } = await openProbe(page, 320, 'tauri');
  const input = chat.locator('textarea[data-role=composer]');
  const send = chat.locator('[data-role=send]');
  await expect(page.locator('output')).toContainText('Ready');
  await page.evaluate(() => { probe.wire.delayReceipts = true; });
  await input.fill('First A');
  await send.click();
  await expect.poll(() => page.evaluate(() => probe.wire.held.length)).toBe(1);
  await expect(input).toHaveValue('First A');
  await page.evaluate(() => probe.chat.switchView('parallel'));
  await expect(chat.locator('[data-id=initial]')).toContainText('Parallel chat fixture');
  await input.fill('B draft');
  await page.evaluate(() => {
    const old = probe.wire.held[0];
    probe.wire.deliver(old.message, old.target);
  });
  await expect(input).toHaveValue('B draft');
  await page.evaluate(() => probe.chat.switchView('main'));
  await expect(chat.locator('[data-id=user-1]')).toHaveText('First A');
  await page.locator('#patch').click();
  const reply = chat.locator('[data-id=reply-1] [data-segment-id=body]');
  await expect(reply).toHaveText('First fragment.');
  await chat.locator('[data-queue-action=stop]').click();
  await expect(page.locator('output')).toContainText('Stopped run-1');
  await input.fill('Returned A');
  await send.click();
  await expect.poll(() => page.evaluate(() => probe.wire.held.length)).toBe(2);
  await page.evaluate(() => {
    const [old, current] = probe.wire.held;
    // Even if every body field matches, a different subscription, area or project must fail.
    for (const route of [old.target, { ...current.target, chatArea: 'parallel' }, { ...current.target, projectId: 'other' }]) {
      probe.wire.deliver(current.message, route);
      probe.wire.deliver({ type: 'message/patch', id: 'reply-1', segments: [{ id: 'body', kind: 'text', text: 'stale' }] }, route);
    }
    probe.wire.deliver(old.message, old.target);
    probe.wire.deliver({ ...current.message, draftRevision: current.message.draftRevision + 1 });
  });
  await expect(input).toHaveValue('Returned A');
  await expect(send).toBeDisabled();
  await expect(reply).toHaveText('First fragment.');
  await input.fill('A newer draft');
  await page.evaluate(() => probe.wire.deliver(probe.wire.held[1].message));
  await expect(input).toHaveValue('A newer draft');
  await expect(send).toBeEnabled();
  expect(await page.evaluate(() => probe.traffic.filter(t => t.type === 'user/cancel').map(t => t.executionId))).toEqual(['run-1']);
  expect(issues).toEqual([]);
});

test('language switching preserves an open question, selected answer and expanded summary', async ({ page }) => {
  const { chat, issues } = await openProbe(page, 320, 'tauri');
  await expect(page.locator('output')).toContainText('Ready');
  await page.evaluate(() => {
    probe.ports[0].receive({ type: 'compaction/finished', beforeTokens: 900, afterTokens: 200, summary: '原文 {value} <strong>literal</strong>' });
  });
  const card = chat.locator('[data-role=compaction-card]');
  await card.locator('button').click();
  await page.evaluate(ask => probe.wire.deliver(ask), samples.messages.ask);
  const choice = chat.locator('.ask-modal__option').first();
  await choice.click();
  const answer = chat.locator('.ask-modal__custom-input');
  await answer.fill('Keep this text · 原文');
  for (const [code, reply, heading] of [['de','Antwort senden','Kontext komprimiert'], ['fr','Envoyer la réponse','Contexte compacté'], ['unsupported','Send reply','Context compacted']]) {
    await page.evaluate(language => probe.chat.updateLanguage(language), code);
    await expect(chat.locator('.ask-modal__btn--primary')).toHaveText(reply);
    await expect(choice).toHaveClass(/is-selected/);
    await expect(answer).toHaveValue('Keep this text · 原文');
    await expect(card).toHaveCount(1);
    await expect(card).toContainText(heading);
    await expect(card.locator('pre')).toBeVisible();
    await expect(card.locator('pre')).toHaveText('原文 {value} <strong>literal</strong>');
  }
  expect(await page.evaluate(() => probe.wire.answers)).toEqual([]);
  await page.evaluate(closed => probe.wire.deliver(closed), samples.messages.closed);
  await expect(answer).toHaveCount(0);
  expect(issues).toEqual([]);
});

test('protocol: missing queue retains the draft; final patch, ask and answer use the original ids', async ({ page }) => {
  const { chat, issues } = await openProbe(page, 760, 'tauri');
  await expect(page.locator('output')).toContainText('Ready');
  const input = chat.locator('textarea[data-role=composer]');
  await page.evaluate(empty => probe.wire.deliver(empty), samples.messages.empty);
  await input.fill('Keep until ready');
  await input.press('Enter');
  await expect(input).toHaveValue('Keep until ready');
  await expect.poll(() => page.evaluate(() => probe.traffic.filter(t => t.type === 'queue/read').length)).toBe(1);
  expect(await page.evaluate(() => probe.traffic.some(t => t.type === 'queue/submit'))).toBe(false);
  await page.evaluate(m => {
    for (const key of ['append', 'patch', 'final', 'idle', 'ask']) probe.wire.deliver(m[key]);
  }, samples.messages);
  const body = chat.locator('[data-id=reply] [data-segment-id=body]');
  await expect(body).toHaveCount(1);
  await expect(body).toHaveText('已完成');
  await chat.locator('.ask-modal__option').first().click();
  await chat.locator('.ask-modal__btn--primary').click();
  await expect.poll(() => page.evaluate(() => probe.wire.answers)).toEqual([samples.messages.answer]);
  await expect(input).toHaveValue('Keep until ready');
  expect(issues).toEqual([]);
});

for (const host of ['vscode', 'tauri']) test(`Z28 R-M2 ${host}: bundled tool links never authorize a read`, async ({page}) => {
  const {chat, issues} = await openProbe(page, 320, host);
  await expect(page.locator('output')).toContainText('Ready');
  const baseline = await page.evaluate(host => {
    const count = probe.traffic.length;
    const message = {type: 'message/append', message: {id: 'report', role: 'assistant', segments: [
      {kind: 'tool', id: 'lookup', tool: {name: 'Lookup', status: 'success',
        input: {path: 'docs/guide.md', file: '/fixture/guide.md', filename: '../notes.md'},
        resultText: ']( then **https://docs.invalid/guide**. [Guide](https://docs.invalid/v2 "Version 2")\n![chart](https://images.invalid/chart.png)'}},
    ]}};
    if (host === 'tauri') probe.wire.deliver(message);
    else window.dispatchEvent(new MessageEvent('message', {data: {type: 'from-extension', message}}));
    return count;
  }, host);
  const card = chat.locator('[data-id=report] [data-tool-name=Lookup]');
  const summary = card.locator('.toolSummary_ZUQaOA');
  await expect(card.locator('a, img')).toHaveCount(0);
  await summary.hover(); await summary.press('Enter');
  const path = card.locator('[role=link]');
  await expect(path).toHaveCount(host === 'vscode' ? 1 : 0);
  await expect(card.locator('pre')).toContainText('docs/guide.md');
  await expect(card.locator('strong a')).toHaveAttribute('href', 'https://docs.invalid/guide');
  await expect(card.locator('a[title="Version 2"]')).toHaveAttribute('href', 'https://docs.invalid/v2');
  await expect(card.locator('a[href]')).toHaveCount(2); await expect(card.locator('img')).toHaveCount(0);
  const traffic = () => page.evaluate(n => probe.traffic.slice(n).map(t => t.type), baseline);
  expect(await traffic()).toEqual([]);
  // Only the simulated extension accepts the legacy request. Never navigate or access a file.
  if (host === 'vscode') {
    await expect(path).toHaveAttribute('title', 'docs/guide.md');
    await path.hover(); await path.focus(); expect(await traffic()).toEqual([]);
    await path.press('Enter'); expect(await traffic()).toEqual(['file/open']);
  } else {
    await card.locator('pre').click(); expect(await traffic()).toEqual([]);
  }
  await summary.press('Space'); await expect(summary).toHaveAttribute('aria-expanded', 'false');
  expect(issues).toEqual([]);
});

test('desktop: a long live reply respects a one-line scroll and long model labels leave room for send', async ({ page }, info) => {
  const { chat, issues } = await openProbe(page, 320, 'tauri');
  await expect(page.locator('output')).toContainText('Ready');
  const list = chat.locator('[data-role=messages]');
  const displayName = '演示模型全称-'.repeat(8);
  const paragraph = '每次更新只在原本贴底时跟随。\n\n';
  await page.evaluate(({ displayName, paragraph, models }) => {
    const model = { providerId: 'test', modelId: 'local', displayName };
    probe.wire.deliver({ ...models, normalModels: [model], currentNormal: model,
      taskFlowModels: [model], currentTaskFlow: { enabled: true, modelId: 'test/local' } });
    probe.wire.deliver({ type: 'message/append', message: { id: 'live', role: 'assistant', pending: true, segments: [
      { id: 'intro', kind: 'code', language: 'ts', text: 'const value = 42;' },
      { id: 'tool', kind: 'tool', tool: { name: 'Read', input: { file_path: 'example.txt' }, status: 'completed', resultText: 'Example output' } },
      { id: 'long', kind: 'text', text: paragraph.repeat(50) },
    ] } });
  }, { displayName, paragraph, models: samples.messages.models });
  await expect(list.locator('code').first()).toContainText('value = 42');
  const tool = list.locator('[data-tool-name=Read]');
  await tool.locator('button').first().click();
  await expect(tool).not.toHaveClass(/is-collapsed/);
  await expect(tool).toContainText('Example output');
  await tool.locator('button').first().click();
  for (const key of ['normal', 'taskflow']) {
    const chip = chat.locator(`[data-role=composer-${key}-chip]`);
    await chip.hover();
    expect(await chip.getAttribute('title')).toContain(displayName);
    await expect(chip).toContainText(displayName);
  }
  await chat.locator('[data-role=composer]').fill('长回复更新期间的草稿');
  await expect(chat.locator('[data-role=send]')).toBeInViewport({ ratio: 1 });
  await expect(chat.locator('body')).toHaveJSProperty('scrollWidth', 320);
  await settle(page);
  const original = await list.evaluate(el => {
    el.scrollTop = el.scrollHeight - el.clientHeight - 24;
    return el.scrollTop;
  });
  expect(original).toBeGreaterThan(0);
  await settle(page);
  for (const n of [60, 75, 90]) {
    await page.evaluate(({ n, paragraph }) => {
      probe.wire.deliver({ type: 'message/patch', id: 'live', pending: n < 90, segments: [
        { id: 'long', kind: 'text', text: paragraph.repeat(n) },
        ...(n === 90 ? [{ id: 'cost', kind: 'usage', usage: { inputTokens: 101, outputTokens: 57 },
          requestUsage: { context: { apiType: 'anthropic' } } }] : []),
      ] });
    }, { n, paragraph });
    await settle(page);
    expect(await list.evaluate(el => el.scrollTop)).toBe(original);
  }
  await expect(list.locator('.assistantUsageFooter_07S1Yg')).toContainText('101');
  await expect(list.locator('[data-segment-id=long] p')).toHaveCount(90);
  // Capture evidence in Chromium only: WebKit's screenshot sync injects an inline style into every frame.
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('stream.png') });
  expect(issues).toEqual([]);
});

test('CC continuation: stale snapshots, locale and expiry never generate a request', async ({page},info)=>{
  await page.clock.install({time:new Date('2026-12-16T12:00:00Z')});
  const {chat,issues}=await openProbe(page,320,'tauri');
  await expect(page.locator('output')).toContainText('Ready');
  await page.clock.pauseAt(new Date('2026-12-16T12:00:15Z'));
  const emit=m=>page.evaluate(m=>probe.wire.deliver(m),m);
  const baseline=await page.evaluate(()=>probe.traffic.length);
  const flow=structuredClone(samples.messages.flowStatus);
  flow.snapshot.workflow.tasks[1].title='Überprüfung-'.repeat(12);
  const panel=chat.locator('[data-role=task-flow-todo-panel]'),clock=panel.locator('[data-role=flow-countdown]');
  await emit(samples.messages.language);await emit(flow);
  await expect(clock).toHaveAttribute('aria-live','off');
  await expect(clock).toHaveText('4 s'); await expect(panel).toContainText('第 2/3 次续推');
  await page.clock.fastForward(2000);await expect(clock).toHaveText('2 s');
  await emit(flow); await expect(clock).toHaveText('2 s');
  for (const language of ['zh-cn','zh-tw','en','ja','ko','fr','de']) {
    await emit({type:'i18n/update',language});
    await expect(clock).toHaveText('2 s');
    expect(await panel.evaluate(el=>el.scrollWidth-el.clientWidth)).toBeLessThanOrEqual(1);
  }
  await expect(panel).toContainText('Modellkosten');
  if(info.project.name==='chromium')await page.screenshot({path:info.outputPath('cc-de.png')});
  await page.clock.fastForward(30000);await expect(clock).toHaveText('Bestätigung ausstehend');
  const s=flow.snapshot;
  await emit({...flow,snapshot:{...s,version:16,revision:4,paused:'noProgress',continuation:{reason:'exhausted',stepId:'reply-two',retriesUsed:3,requiresReview:false}}});
  await emit(flow);await expect(clock).toHaveCount(0);await expect(panel).toContainText('kein Fortschritt');
  await emit({type:'taskFlow/status',snapshot:null});await expect(panel).toHaveCount(0);
  expect(await page.evaluate(n=>probe.traffic.slice(n).filter(t=>/^(queue|user|taskFlow|imageGeneration)\//.test(t.type)),baseline)).toEqual([]);
  expect(issues).toEqual([]);
});

test('protocol: response time stays fixed through silence, permission and step changes', async ({page}) => {
  await page.clock.install({time: new Date('2026-12-16T12:00:00Z')});
  const {chat, issues} = await openProbe(page, 320, 'tauri');
  await expect(page.locator('output')).toContainText('Ready');
  await page.clock.pauseAt(new Date('2026-12-16T12:00:15Z'));
  const queue = chat.locator('[data-role=task-queue]');
  const elapsed = queue.locator('.task-queue__elapsed');
  const time = queue.locator('li time');
  const send = (message, executionId) => page.evaluate(([m, id]) => probe.wire.deliver(m, undefined, id ? {executionId:id} : {}), [message, executionId]);
  await send(samples.messages.language);
  const row = {...samples.messages.queue.snapshot.items[0], executionId:'run-1'};
  const snapshot = {queueId:'q', version:10, generation:3, items:[row], paused:null};
  await send({type:'queue/snapshot', snapshot});
  await send(samples.messages.running, 'run-1');
  const receipt = {...samples.messages.activity,lastModelResponseAtMs:await page.evaluate(()=>new Date(2026,11,16,9,8,7,50).getTime()),elapsedMs:7050};
  await send(receipt);
  await expect(time).toHaveText('09:08:07');
  await expect(elapsed).toHaveText('已用时 7 秒');
  await page.clock.fastForward(30000);
  await expect(elapsed).toHaveText('已用时 37 秒');
  await expect(time).toHaveText('09:08:07');
  await send({...receipt,clockRevision:2,counting:false,waitingFor:'permission',elapsedMs:37050});
  await expect(queue.locator('.task-queue__badge')).toHaveText('等待授权');
  await page.clock.fastForward(90000);
  await expect(elapsed).toHaveText('已用时 37 秒');
  await send({...receipt,clockRevision:3,counting:false,waitingFor:'question',elapsedMs:37050});
  await expect(queue.locator('.task-queue__badge')).toHaveText('等待回答');
  await page.clock.fastForward(15000);
  await expect(elapsed).toHaveText('已用时 37 秒');
  await send({...receipt,clockRevision:4,elapsedMs:37050});
  await page.clock.fastForward(36000);
  await expect(time).toHaveText('09:08:07');
  await expect(elapsed).toHaveText('已用时 1 分 13 秒');
  await send(samples.messages.idle);
  await page.clock.fastForward(4000);
  await expect(time).toHaveCount(0);
  await expect(elapsed).toHaveCount(0);
  const next = {...receipt,executionId:'run-2',activitySeq:1,elapsedMs:73050};
  await send({type:'queue/snapshot',snapshot:{...snapshot,version:11,items:[{...row,executionId:'run-2'}],activity:next}});
  await send(samples.messages.running, 'run-2');
  await send({...receipt,activitySeq:1000,lastModelResponseAtMs:0});
  await expect(time).toHaveText('09:08:07');
  await expect(elapsed).toHaveText('已用时 1 分 13 秒');
  await send(samples.messages.idle);
  await expect(time).toHaveCount(0);
  expect(issues).toEqual([]);
});

test('queue batch: stable rows, counts, disclosure, editor selection and result permissions', async ({page},info)=>{
  const {chat,issues}=await openProbe(page,760,'tauri');
  await expect(page.locator('output')).toContainText('Ready');
  const emit=m=>page.evaluate(m=>probe.wire.deliver(m),m);
  await emit({type:'i18n/update',language:'zh-cn'});
  const queue=chat.locator('[data-role=task-queue]'), count=queue.locator('.task-queue__count');
  const action=k=>queue.locator(`[data-queue-action=${k}]`);
  const toggle=action('toggle');
  let version=20;
  const long='C：'+ 'report-file-name-'.repeat(6)+'总结.md';
  const make=(number,state,title)=>({itemId:'i'+number,number,state,title,attachmentCount:0,canReadDetail:false});
  const a=make(1,'running','准备参考图'), b=make(2,'waiting','生成预览'), c=make(3,'waiting',long), d=make(4,'waiting','核对尺寸');
  async function send(rows,phase='active',id='i1',paused=null) {
    const items=rows.filter(i=>['editing','waiting','running','unknown'].includes(i.state)).map(i=>({itemId:i.itemId,revision:2,state:i.state,sequence:20+i.number,text:i.title,attachments:[],...(i.state==='running'||i.state==='unknown'?{executionId:'run'+i.number}:{})}));
    const batch={format:1,atVersion:++version,id,phase,total:rows.length,completed:rows.filter(r=>r.state==='succeeded').length,rows,currentItemId:items[0]?.itemId};
    await emit({type:'queue/snapshot',snapshot:{queueId:'batch-q',version,items,batch,paused,canManage:true,generation:1,...(phase==='review'?{unknownId:'run1'}:{})}});
  }
  await send([a,b,c]);
  await page.evaluate(()=>probe.wire.deliver({type:'chat/running',running:true},undefined,{executionId:'run1'}));
  await expect(count).toHaveText('0/3');
  await expect(action('begin')).toHaveCount(2);
  await toggle.click(); await send([a,c,d]);
  await expect(toggle).toHaveAttribute('aria-expanded','false');
  await expect(toggle).toContainText('准备参考图');
  await expect(action('pause')).toBeVisible(); await expect(action('stop')).toBeVisible();
  await toggle.click();
  await expect(queue.locator('.task-queue__sequence')).toHaveText(['#1','#3','#4']);
  const edit={...d,state:'editing'};
  await send([a,c,edit]);
  const field=queue.locator('textarea'); await field.fill('草稿尚未保存');
  await field.evaluate(el=>{el.setSelectionRange(1,5,'backward'); window.batchEdit=el; window.batchFirst=el.closest('ol').firstElementChild;el.dispatchEvent(new CompositionEvent('compositionstart',{bubbles:true}));});
  const done={...a,state:'succeeded',resultPreview:'已保存参考图',previewTruncated:false,canReadDetail:true};
  await send([done,{...c,state:'running'},edit]);
  await expect(count).toHaveText('1/3');
  await expect(field).toBeFocused(); await expect(field).toHaveValue('草稿尚未保存');
  expect(await field.evaluate(el=>[el===window.batchEdit,el.closest('ol').firstElementChild===window.batchFirst,el.selectionStart,el.selectionEnd,el.selectionDirection])).toEqual([true,true,1,5,'backward']);
  await field.evaluate(el=>el.dispatchEvent(new CompositionEvent('compositionend',{bubbles:true})));
  await expect(queue.locator('li').first().locator('[data-queue-action=remove]')).toHaveCount(0);
  await expect(queue.locator('progress')).toHaveJSProperty('value',1);
  await expect(queue.locator('progress')).toHaveJSProperty('max',3);
  if(info.project.name==='chromium')await page.screenshot({path:info.outputPath('batch-editor.png')});
  await emit({type:'chat/running',running:false});
  const failed={...c,state:'failed'};
  await send([done,failed,{...d,state:'succeeded'}],'ended');
  await expect(count).toHaveText('2/3'); await expect(toggle).toContainText('已结束'); await expect(toggle).toContainText('1 项失败');
  await expect(action('stop')).toHaveCount(0); await expect(action('pause')).toHaveCount(0); await expect(action('remove')).toHaveCount(0);
  await expect(action('copy')).toHaveCount(1);
  await page.setViewportSize({width:320,height:800}); await queue.locator('li').nth(1).locator('.task-queue__text').hover();
  await expect(queue.locator('li').nth(1).locator('.task-queue__text')).toHaveAttribute('title',long);
  expect(await queue.evaluate(el=>el.scrollWidth-el.clientWidth)).toBeLessThanOrEqual(1);
  if(info.project.name==='chromium')await page.screenshot({path:info.outputPath('batch-failed.png')});
  await toggle.click(); await send([{...done,itemId:'new'}],'succeeded','new');
  await expect(toggle).toHaveAttribute('aria-expanded','true');await expect(toggle).toContainText('全部完成');
  await send([{...a,state:'unknown'}],'review','i1','unknown');
  await expect(queue).toContainText('待核对');await expect(count).toHaveText('0/1');await expect(action('begin')).toHaveCount(0);
  await send([{...a,state:'skipped'}],'ended');await expect(queue).toContainText('已跳过，结果未知');await expect(count).toHaveText('0/1');
  expect(issues).toEqual([]);
});

test('queue batch: 55 rows keep scroll, header and read-only controls across languages', async ({page},info)=>{
  const {chat,issues}=await openProbe(page,760,'tauri');
  await expect(page.locator('output')).toContainText('Ready');
  const queue=chat.locator('[data-role=task-queue]'), list=queue.locator('ol');
  const send=m=>page.evaluate(m=>probe.wire.deliver(m),m);
  let version=30;
  const rows=Array.from({length:55},(_,n)=>({itemId:'task'+n,number:n+1,title:'Protokoll-'+ 'lange-Dateinamen-'.repeat(6)+n,
    attachmentCount:0,state:n===0?'running':'waiting',canReadDetail:false}));
  async function publish(canManage=true){
    const items=rows.filter(r=>!r.canReadDetail).map(r=>({itemId:r.itemId,revision:1,state:r.state,text:r.title,sequence:r.number,
      attachments:[],...(r.state==='running'?{executionId:'owner'}:{})}));
    const batch={format:1,id:'task0',atVersion:++version,rows,phase:'active',total:55,completed:55-items.length,currentItemId:items[0].itemId};
    await send({type:'queue/snapshot',snapshot:{queueId:'large',version,items,batch,canManage,paused:null}});
  }
  await publish();
  await page.evaluate(()=>probe.wire.deliver({type:'chat/running',running:true},undefined,{executionId:'owner'}));
  await expect(queue.locator('li')).toHaveCount(55);
  await expect(queue.getByRole('progressbar')).toHaveAccessibleName(/0\/55/);
  await expect(queue.locator('progress')).toHaveCSS('clip-path','inset(50%)');
  await list.evaluate(el=>{ el.scrollTop=850; });
  const position=()=>list.evaluate(el=>{
    const top=el.getBoundingClientRect().top, first=Array.from(el.children).find(row=>row.getBoundingClientRect().bottom>top);
    return [first.dataset.itemId,Math.round(first.getBoundingClientRect().top-top),Math.round(el.parentElement.querySelector('.task-queue__bar').getBoundingClientRect().top)];
  });
  const before=await position();
  Object.assign(rows[0],{state:'succeeded',resultPreview:'Nur ein bestätigtes Ergebnis',previewTruncated:false,canReadDetail:true});
  rows[1].state='running';await publish();
  await expect(queue.locator('.task-queue__count')).toHaveText('1/55');
  expect(await position()).toEqual(before);
  for(const width of [760,320]) {
    await page.setViewportSize({width,height:800});
    for(const mode of ['dark','light']) {
      if (await chat.locator('html').getAttribute('data-theme')!==mode) await page.locator('#theme').click();
      await expect(chat.locator('html')).toHaveAttribute('data-theme',mode);
      for (const language of ['zh-cn','zh-tw','en','ja','ko','fr','de']) {
        await send({type:'i18n/update',language});
        await list.evaluate(el=>{el.scrollTop=el.scrollHeight;});
        await expect(list.locator('li').last()).toBeInViewport();
        const metrics=await queue.evaluate(el=>{
          const ol=el.querySelector('ol'),tail=ol.lastElementChild;
          return [el.ownerDocument.documentElement.clientWidth,el.clientWidth, Math.max(el.scrollWidth-el.clientWidth,ol.scrollWidth-ol.clientWidth),Math.round(tail.getBoundingClientRect().bottom-ol.getBoundingClientRect().bottom)];
        });
        expect(metrics[0]).toBe(width);expect(metrics[2]).toBeLessThanOrEqual(1);expect(metrics[3]).toBeLessThanOrEqual(1);
        if(language==='de') {
          console.log('batch layout', info.project.name,mode,metrics);
          await list.locator('li').last().locator('.task-queue__text').hover();
          // Playwright's WebKit screenshot sync inserts an inline <style> even
          // with caret:'initial'. Keep CSP and every layout assertion on both engines.
          if (info.project.name==='chromium' && width===320 && mode==='light') await page.screenshot({path:info.outputPath('batch-long.png')});
        }
      }
    }
  }
  await publish(false);
  await expect(queue.locator('[data-queue-action=stop],[data-queue-action=pause],[data-queue-action=begin],[data-queue-action=remove]')).toHaveCount(0);
  await send({type:'chat/running',running:false});
  await send({type:'queue/snapshot',snapshot:{queueId:'large',version:++version,items:[],paused:'manual',canManage:true}});
  await expect(queue).not.toContainText('0/0'); await expect(queue.locator('[data-queue-action=pause]')).toBeVisible();
  expect(await page.evaluate(()=>probe.wire.controls)).toEqual([]);
  expect(issues).toEqual([]);
});

test('task process: late snapshots, duplicate append, usage-only revision and language switch', async ({page})=>{
  const {chat,issues}=await openProbe(page,760,'tauri');
  await expect(page.locator('output')).toContainText('Ready');
  const task = structuredClone(samples.messages.taskPatch);
  task.taskView.projectId='probe';
  task.segments[0].modelRequestId='mr-1';
  const {type,...body}=task;
  const row={...body,role:'assistant',pending:false};
  const send = m=>page.evaluate(value=>probe.wire.deliver(value),m);
  await send({type:'message/append',message:row});
  const reply=chat.locator('[data-id=cli-reply-run-1]');
  const toggle=reply.locator('.task-process__toggle');
  await expect(toggle).toHaveAttribute('aria-expanded','false');
  await toggle.focus();await toggle.press('Space');
  await expect(toggle).toHaveAttribute('aria-expanded','true');
  const stale={...row,taskView:{...row.taskView,viewRevision:1,phase:'running'},segments:[{id:'a',kind:'text',executionId:'run-1',text:'旧快照'}]};
  await send({type, ...stale});
  await send({type:'message/append',message:row});
  await send({type:'session/init',historyOnly:true,replace:true,messages:[stale]});
  // A delayed pre-append read cannot remove an already painted task or change its owner order.
  await send({type:'session/init',historyOnly:true,replace:true,messages:[]});
  await send({type,...stale,taskView:{...stale.taskView,viewRevision:3999999,executionAliases:['run-2','run-1']}});
  await expect(reply).toHaveCount(1);
  await expect(reply).not.toContainText('旧快照');
  await expect(reply.locator('[data-final-part=true]')).toHaveText('答案');
  await send(samples.messages.requestUsage);
  await send({...task,segments:[...task.segments,{id:'cli-usage-mr-1',kind:'usage',executionId:'run-1',modelRequestId:'mr-1',usageRevision:3,native:true,usage:{inputTokens:321,outputTokens:1,cacheCreationInputTokens:0,cacheReadInputTokens:0}}]});
  await expect(reply.locator('.assistantUsageFooter_07S1Yg')).toHaveText(/321/);
  await send({type:'i18n/update',language:'de'});
  await expect(toggle).toHaveAttribute('aria-expanded','true');
  await expect(toggle).toContainText('Abgeschlossen');
  await toggle.press('Enter');
  await expect(toggle).toHaveAttribute('aria-expanded','false');
  await expect(reply.locator('.task-answer')).toBeVisible();
  expect(issues).toEqual([]);
});

test('protocol: scoped request receipts require a live binding and a newer revision', async ({page}) => {
  const { chat, issues } = await openProbe(page, 320, 'tauri');
  await expect(page.locator('output')).toContainText('Ready');
  await page.evaluate(m => {
    probe.wire.deliver(m.append);
    probe.wire.deliver(m.requestUsage);
    probe.wire.deliver(m.scopedPatch);
  }, samples.messages);
  const reply = chat.locator('[data-id=reply]');
  const foot = reply.locator('.assistantUsageFooter_07S1Yg');
  await expect(reply).toContainText('准备');
  await expect(foot).toHaveCount(0);
  await page.evaluate(m => {
    probe.wire.deliver(m);
    probe.wire.deliver({...m, usageRevision:1, summary:{...m.summary, inputTokens:777}});
    probe.wire.deliver({...m, executionId:'another', usageRevision:3, summary:{...m.summary, inputTokens:777, context:{...m.summary.context, executionId:'another'}}});
  }, samples.messages.requestUsage);
  await expect(foot).toHaveCount(1);
  await expect(foot).toContainText('84.62%');
  await expect(foot).not.toContainText('777');
  await expect(reply.locator('.requestUsageHeader')).toHaveCount(0);
  expect(issues).toEqual([]);
});

test('protocol: a final patch does not move a reader, and queue controls use the displayed revision', async ({ page }) => {
  const { chat, issues } = await openProbe(page, 760, 'tauri');
  await expect(page.locator('output')).toContainText('Ready');
  const list = chat.locator('[data-role=messages]');
  await page.evaluate(m => {
    const history = Array.from({ length: 40 }, (_, i) => ({ id: `before-${i}`, role: 'assistant',
      createdAt: i + 1, segments: [{ id: 'text', kind: 'text', text: `Navigation result ${i}.` }] }));
    probe.wire.deliver({ type: 'session/init', messages: history, replace: true });
    probe.wire.deliver(m.append);
    probe.wire.deliver(m.patch);
  }, samples.messages);
  await settle(page);
  await list.evaluate(el => { el.scrollTop = 140; });
  await settle(page);
  await page.evaluate(m => { probe.wire.deliver(m.final); probe.wire.deliver(m.idle); }, samples.messages);
  await settle(page);
  expect(await list.evaluate(el => el.scrollTop)).toBe(140);
  await expect(chat.locator('[data-id=reply] [data-segment-id=body]')).toHaveText('已完成');
  await page.evaluate(queue => probe.wire.deliver(queue), samples.messages.queue);
  const action = key => chat.locator(`[data-queue-action=${key}]`);
  await action('pause').click();
  await page.evaluate(q => probe.wire.deliver({ type: 'queue/snapshot', snapshot: { ...q, paused: 'manual', version: 10 } }), samples.messages.queue.snapshot);
  await action('pause').click();
  await action('begin').click();
  await action('pick').click();
  await action('preview').click();
  await chat.locator('[data-edit-id=e]').fill('Revised');
  await action('save').click();
  await expect.poll(() => page.evaluate(() => probe.wire.controls.map(m => m.type))).toEqual([
    'queue/pause', 'queue/resume', 'queue/edit', 'queue/pick', 'queue/preview', 'queue/edit',
  ]);
  const controls = await page.evaluate(() => probe.wire.controls);
  expect(controls[0]).toMatchObject(samples.messages.pause);
  expect(controls[1]).toMatchObject({ ...samples.messages.resume, version: 10 });
  expect(controls[2]).toMatchObject(samples.messages.edit);
  expect(controls[3]).toMatchObject({ ...samples.messages.pick, requestId: expect.any(String) });
  expect(controls[4]).toMatchObject({ ...samples.messages.preview, requestId: expect.any(String) });
  expect(controls[5]).toMatchObject({ ...samples.messages.save, text: 'Revised' });
  expect(issues).toEqual([]);
});


test('Z19 partial tail after remount',async({page},info)=>{
  const {chat,issues}=await openProbe(page,760,'tauri');await expect(page.locator('output')).toContainText('Ready');
  const emit=m=>page.evaluate(m=>probe.wire.deliver(m),m);
  const {type,...clear}=structuredClone(samples.messages.clearGap);
  const v=clear.taskView;v.queueId='probe-main';v.projectId='probe';v.viewRevision=4000000;v.clearTail=['run-2','run-3'];
  const {clearTail,...a}=v;
  const old={...clear,role:'assistant',taskView:{...a,phase:'review',executionAliases:['run-1','run-3'],viewRevision:3999999},segments:[...clear.segments,{id:'b',executionId:'run-3',kind:'text',text:'临时内容'}]};
  await emit({type:'message/append',message:old});
  const row=chat.locator('[data-id=cli-reply-run-1]');await expect(row).toContainText('临时内容');
  await emit({type,...clear});
  console.log('Z19 tail',info.project.name,await row.getAttribute('data-task-phase'),'live',(await row.textContent()).includes('临时内容'));
  await expect(row).toHaveAttribute('data-task-phase','cleared');await expect(row).not.toContainText('临时内容');
  await expect(row).toHaveAttribute('data-execution-aliases','run-1');expect(issues).toEqual([]);
});

test('Z19 only a confirmed keep-step changes the live review; late init never rolls it back',async({page})=>{
  const {chat,issues}=await openProbe(page,760,'tauri');await expect(page.locator('output')).toContainText('Ready');
  const emit=m=>page.evaluate(m=>probe.wire.deliver(m),m);
  const {type,...body}=structuredClone(samples.messages.taskSummary);
  const base={...body.taskView,projectId:'probe',queueId:'probe-main'};
  const live={...body,role:'assistant',pending:false,taskView:{...base,phase:'review',executionAliases:['run-1','run-2'],viewRevision:2999999},
    segments:[...body.segments,{kind:'text',executionId:'run-2',id:'live',text:'不覆盖'}]};
  await emit({type:'message/append',message:live});
  const row=chat.locator('[data-id=cli-reply-run-1]'),toggle=row.locator('.task-process__toggle');
  const fact=structuredClone(samples.messages.keptStep);fact.snapshot.queueId=base.queueId;fact.snapshot.items[0].text='保留步骤';
  const pause=structuredClone(samples.messages.linkedPause);Object.assign(pause.taskView,{projectId:base.projectId,queueId:base.queueId});
  pause.segments=[{executionId:'run-1',id:'old',kind:'text',text:'过期正文'}];
  await emit({...fact,snapshot:{...fact.snapshot,keptStep:undefined}});await emit(pause);await expect(row).toHaveAttribute('data-task-phase','review');
  await emit(fact);
  for(const change of [{phaseVersion:13},{itemId:'other'},{phaseLink:{...pause.taskView.phaseLink,executionId:'other'}},
      {phaseLink:{...pause.taskView.phaseLink,generation:4}},{phaseLink:{...pause.taskView.phaseLink,turn:3}}]) {
    await emit({...pause,taskView:{...pause.taskView,...change}});await expect(row).toHaveAttribute('data-task-phase','review');
  }
  await emit({...pause,historyOnly:false});await expect(row).toHaveAttribute('data-task-phase','review');
  await toggle.hover();await toggle.press('Space');await expect(toggle).toHaveAttribute('aria-expanded','false');
  const image=row.locator('[data-task-segment=a]'),usage=row.locator('[data-task-segment=b]');
  await image.evaluate(el=>{window.liveImage=el;});await usage.evaluate(el=>{window.liveUsage=el;});
  await emit(pause);await expect(row).toHaveAttribute('data-task-phase','paused');await expect(toggle).toBeFocused();
  await expect(toggle).toHaveAttribute('aria-expanded','false');await expect(row).toHaveAttribute('data-task-revision','2999999');
  expect(await image.evaluate(el=>window.liveImage===el)).toBe(true);expect(await usage.evaluate(el=>window.liveUsage===el)).toBe(true);
  await emit({type,...live,historyOnly:true});await emit({type:'session/init',replace:true,historyOnly:true,messages:[live]});
  await expect(row).toHaveAttribute('data-task-phase','paused');await expect(row).toContainText('不覆盖');await expect(row).not.toContainText('过期正文');
  await expect(row.locator('[data-final-part],.task-final-copy')).toHaveCount(0);expect(issues).toEqual([]);
});

test('Z22 leading keeps require every original turn in order and a non-final mounted reply',()=>{
  const q=structuredClone(samples.messages.twoKept.snapshot);
  const [second,third]=q.keptSteps, first={...second,turn:1,executionId:'run-1'};
  q.keptSteps=[first,second,third];
  const row={pending:false,segments:[],taskView:{...samples.messages.localReview.taskView,viewRevision:3000003,executionAliases:['run-1','run-2','run-3']}};
  const verify=(view={},queue={})=>verifiedLeadingKeeps({...row,taskView:{...row.taskView,...view}},{...q,...queue});
  expect(verify()).toBe(true);
  expect(verify({executionAliases:['run-3']})).toBe(true);
  expect(verify({executionAliases:['run-1','run-3'],viewRevision:3999999})).toBe(true);
  for (const keptSteps of [[second,third],[first,third],[first,second],[first,third,second],
    [first,second,{...third,generation:4}],[first,{...second,executionId:'run-1'},third],
    [{...first,executionId:'other'},second,third],[first,second,{...third,extra:true}]]) {
    expect(verify({executionAliases:['run-3']},{keptSteps})).toBe(false);
  }
  for (const view of [{phase:'cleared'},{phase:'succeeded'},{phase:'running'},{viewRevision:3000000},
    {phaseVersion:q.version},{executionAliases:['run-2','run-1','run-3']},{executionAliases:['run-2']}]) expect(verify(view)).toBe(false);
  expect(verify({},{keptStep:second})).toBe(false);
  expect(verify({},{paused:'unknown'})).toBe(false);
  expect(verify({},{items:[{...q.items[0],executionId:'claimed'}]})).toBe(false);
  expect(verifiedLeadingKeeps({...row,pending:true},q)).toBe(false);
  expect(verifiedLeadingKeeps({...row,segments:[{final:true}]},q)).toBe(false);
});

test('Z22 verifiedPhase rejects conflicting links, suffixes and terminal reversals',()=>{
  const q=structuredClone(samples.messages.twoKept.snapshot), [second,third]=q.keptSteps;
  const a=samples.messages.localReview.taskView;
  const b={...samples.messages.linkedPause.taskView,phaseLink:second,phaseVersion:q.version};
  const durable={...a,viewRevision:2999999}, same={...durable,phase:'paused',phaseVersion:q.version};
  for(const rev of [2000001,2000003,2999998,2999999])expect(verifiedPhase({...a,viewRevision:rev},b,q)).toBe(true);
  expect(verifiedPhase(durable,same,q)).toBe(true);
  expect(verifiedPhase(durable,{...same,phaseLink:third},q)).toBe(true);
  const predecessor={...b,phase:'betweenSteps',phaseLink:undefined,phaseVersion:undefined};
  const directlyPaused={...b,phaseLink:third};
  expect(verifiedPhase(predecessor,directlyPaused,q)).toBe(true);
  for(const phaseLink of [second,{...third,generation:third.generation-1},{...third,executionId:'other'}]) {
    expect(verifiedPhase(predecessor,{...b,phaseLink},q)).toBe(false);
  }
  expect(verifiedPhase(predecessor,directlyPaused,{...q,keptSteps:undefined})).toBe(false);
  for(const wrong of [second,{...third,generation:third.generation+1},{...third,executionId:'other'}]) {
    expect(verifiedPhase(durable,{...same,phaseLink:wrong},q)).toBe(false);
  }
  for(const change of [{viewRevision:2000000},{viewRevision:3000003},{phaseVersion:q.version},
    ...['running','paused','cleared','succeeded','cancelled','failed'].map(phase=>({phase}))]) {
    expect(verifiedPhase({...a,...change},b,q)).toBe(false);
  }
  for(const change of [{phase:'review'},{phaseVersion:19},{queueId:'other'},{anchorId:'other'},
    {executionAliases:['run-X']},{phaseLink:undefined},{phaseLink:third},{phaseLink:{...second,generation:3}}]) {
    expect(verifiedPhase(a,{...b,...change},q)).toBe(false);
  }
  for(const change of [{keptSteps:undefined},{keptSteps:[]},{keptSteps:[second,second]},
    {keptSteps:[third,second]},{keptSteps:[second,{...third,executionId:second.executionId}]},
    {keptSteps:[{...second,generation:4},third]},{keptStep:second},{paused:'unknown'},
    {items:[{...q.items[0],displayTurn:undefined}]},{items:[{...q.items[0],executionId:'run-3'}]}]) {
    expect(verifiedPhase(a,b,{...q,...change})).toBe(false);
  }
});

test('Z22 a successor kept between polls pauses the mounted predecessor without a new body',async({page})=>{
  const {chat,issues}=await openProbe(page,320,'tauri');await expect(page.locator('output')).toContainText('Ready');
  const emit=m=>page.evaluate(m=>probe.wire.deliver(m),m);
  const {type,...body}=structuredClone(samples.messages.taskSummary);
  const v={...body.taskView,projectId:'probe',queueId:'probe-main',viewRevision:1999999,phase:'betweenSteps'};
  await emit({type:'message/append',message:{...body,role:'assistant',pending:true,taskView:v}});
  const row=chat.locator('[data-id=cli-reply-run-1]');
  const fact=structuredClone(samples.messages.keptStep);fact.snapshot.queueId=v.queueId;
  const patch={type,...body,pending:false,historyOnly:true,segments:[],taskView:{...v,phase:'paused',phaseVersion:fact.snapshot.version,phaseLink:fact.snapshot.keptStep}};
  await emit({...fact,snapshot:{...fact.snapshot,keptStep:undefined}});await emit(patch);
  await expect(row).toHaveAttribute('data-task-phase','betweenSteps');
  await emit(fact);await emit(patch);
  await expect(row).toHaveAttribute('data-task-phase','paused');await expect(row).toHaveAttribute('data-pending','false');
  await expect(row).toHaveAttribute('data-task-revision','1999999');await expect(row.locator('[data-task-segment=a]')).toHaveCount(1);
  await expect(row.locator('[data-final-part],.task-final-copy')).toHaveCount(0);expect(issues).toEqual([]);
});

for(const durable of [false,true])test(`Z22 two proofs retain mounted body durable=${durable}`,async({page})=>{
  const {chat,issues}=await openProbe(page,320,'tauri');await expect(page.locator('output')).toContainText('Ready');
  const emit=m=>page.evaluate(m=>probe.wire.deliver(m),m);
  const {type,...body}=structuredClone(samples.messages.taskSummary);
  const v={...samples.messages.localReview.taskView,projectId:'probe',queueId:'probe-main',viewRevision:durable?2999999:2000003};
  const live={...body,role:'assistant',pending:false,taskView:v,segments:[...body.segments,{id:'local',kind:'text',text:'保留的当前正文',executionId:'run-2'}]};
  const fact=structuredClone(samples.messages.twoKept);fact.snapshot.queueId=v.queueId;fact.snapshot.items[0].text='步骤';
  const b=durable?{...v,phase:'paused',phaseLink:fact.snapshot.keptSteps[1]}:{...samples.messages.linkedPause.taskView,projectId:v.projectId,queueId:v.queueId,phaseLink:fact.snapshot.keptSteps[0]};
  const patch={...body,type,pending:false,historyOnly:true,taskView:{...b,phaseVersion:20},segments:[{id:'old',kind:'text',text:'旧正文',executionId:'run-1'}]};
  const row=chat.locator('[data-id=cli-reply-run-1]');
  await emit({type:'message/append',message:live});await emit(patch);await expect(row).toHaveAttribute('data-task-phase','review');
  await emit(fact);
  for(const change of [{historyOnly:false},{taskView:{...patch.taskView,phaseVersion:19}}]){
    await emit({...patch,...change});await expect(row).toHaveAttribute('data-task-phase','review');
  }
  await emit(patch);await expect(row).toHaveAttribute('data-task-phase','paused');
  await emit({type:'session/init',replace:true,historyOnly:true,messages:[live]});
  await expect(row).toHaveAttribute('data-task-phase','paused');await expect(row).toHaveAttribute('data-pending','false');
  await expect(row).toHaveAttribute('data-task-revision',String(v.viewRevision));await expect(row).toHaveAttribute('data-execution-aliases','run-1 run-2');
  await expect(row).toContainText('保留的当前正文');await expect(row).not.toContainText('旧正文');
  await expect(row.locator('[data-final-part],.task-final-copy')).toHaveCount(0);expect(issues).toEqual([]);
});

test('Z19 tail subsets keep original ordinals and all saved bodies',async({page},info)=>{
  const {chat,issues}=await openProbe(page,760,'tauri');await expect(page.locator('output')).toContainText('Ready');
  const emit=m=>page.evaluate(m=>probe.wire.deliver(m),m);
  let cases=0;
  for (const start of [1,4]) for (const ids of [[0],[0,1],[0,2],[0,1,2]]) {
    const id=n=>`case${cases}-run${n}`, anchorId=id(0);
    const text=n=>({id:`part${n}`,kind:'text',executionId:id(n),text:n?'临时'+n:'原文'});
    const {type,...body}=structuredClone(samples.messages.multiTail);body.id=`cli-reply-${anchorId}`;
    const v={...body.taskView,projectId:'probe',queueId:'probe-main',itemId:`i${cases}`,anchorId,executionAliases:[anchorId],
      clearTail:[id(1),id(2)],viewRevision:(start+3)*1000000};
    const {clearTail,...prior}=v;
    const live={...body,role:'assistant',taskView:{...prior,phase:'paused',executionAliases:ids.map(id),viewRevision:(start+ids.at(-1))*1000000+999999},segments:ids.map(text)};
    await emit({type:'message/append',message:live});const row=chat.locator(`[data-id="${body.id}"]`);
    const clear={type,...body,segments:[text(0)],taskView:v};
    for(const bad of [{segments:[]},{segments:[{...text(0),text:'替换'}]},{historyOnly:false},
        {taskView:{...v,viewRevision:v.viewRevision+1000000}},{taskView:{...v,clearTail:[id(2),id(1)]}},
        {taskView:{...v,clearTail:[id(1),id(3)]}},{taskView:{...v,queueId:'other'}}]) {
      if (bad.taskView?.clearTail!==v.clearTail && bad.taskView && !ids.includes(2)) continue;
      await emit({...clear,...bad});await expect(row).toHaveAttribute('data-task-phase','paused');
    }
    await emit(clear);await expect(row).toHaveAttribute('data-task-phase','cleared');await expect(row).toHaveAttribute('data-pending','false');
    await expect(row).toHaveAttribute('data-execution-aliases',anchorId);await expect(row).toContainText('原文');await expect(row).not.toContainText('临时');
    cases++;
  }
  console.log('Z19 subsets',info.project.name,cases);expect(issues).toEqual([]);
});

test('Z13 only exact reviewed suffix can retire lost aliases',async({page})=>{
  const {chat,issues}=await openProbe(page,760,'tauri');await expect(page.locator('output')).toContainText('Ready');
  const emit=m=>page.evaluate(m=>probe.wire.deliver(m),m);
  const {type,...clear}=structuredClone(samples.messages.clearGap);
  const view=clear.taskView;view.queueId='probe-main';view.projectId='probe';view.viewRevision=4000000;view.clearTail=['run-2','run-3'];
  const {clearTail,...prior}=view;
  const live={...clear,role:'assistant',taskView:{...prior,phase:'review',executionAliases:['run-1','run-2','run-3'],viewRevision:3999999},segments:[...clear.segments,{id:'b',executionId:'run-2',kind:'text',text:'仅实时'}]};
  await emit({type:'message/append',message:live});
  const reply=chat.locator('[data-id=cli-reply-run-1]');await expect(reply).toContainText('仅实时');
  for(const taskView of [prior,{...view,clearTail:['run-3','run-2']},{...view,clearTail:['run-3']},{...view,itemId:'other'},{...view,queueId:'other'}]){
    await emit({type,...clear,taskView});await expect(reply).toHaveAttribute('data-task-phase','review');
  }
  await emit({type,...clear,segments:[]});await expect(reply).toHaveAttribute('data-task-phase','review');
  await emit({type,...clear});await expect(reply).toHaveAttribute('data-task-phase','cleared');
  await emit({type:'session/init',replace:true,historyOnly:true,messages:[live]});
  await expect(reply).toHaveAttribute('data-task-phase','cleared');await expect(reply).toContainText('原回复');await expect(reply).not.toContainText('仅实时');
  await expect(reply).toHaveAttribute('data-execution-aliases','run-1');expect(issues).toEqual([]);
});

test('Z13 same revision pause needs matching queue and preserves live tools and usage',async({page})=>{
  const {chat,issues}=await openProbe(page,760,'tauri');await expect(page.locator('output')).toContainText('Ready');
  const emit=m=>page.evaluate(m=>probe.wire.deliver(m),m);
  const {type,...body}=structuredClone(samples.messages.taskSummary);
  const v={...body.taskView,projectId:'probe',queueId:'probe-main',viewRevision:1999999,phase:'betweenSteps'};
  const first={...body,role:'assistant',pending:true,taskView:v};
  const fact=(version,paused,state='waiting')=>emit({type:'queue/snapshot',snapshot:{queueId:'probe-main',version,paused,items:[{itemId:'i',revision:2,state,displayAnchor:v.anchorId,displayTurn:1,text:'step',attachments:[]}]}});
  await fact(41,null);await emit({type:'message/append',message:first});
  const reply=chat.locator('[data-id=cli-reply-run-1]');await expect(reply).toHaveAttribute('data-task-phase','betweenSteps');
  const pause={type,...first,pending:false,historyOnly:true,taskView:{...v,phase:'paused',phaseVersion:42},segments:[]};
  await emit(pause);await expect(reply).toHaveAttribute('data-task-phase','betweenSteps');
  await fact(42,'manual');await emit(pause);await expect(reply).toHaveAttribute('data-task-phase','paused');
  await emit({type,...first});await emit({type:'session/init',replace:true,historyOnly:true,messages:[first]});
  const usage=structuredClone(first.segments.at(-1));usage.usageRevision=3;usage.usage.inputTokens=987;
  await emit({type,...first,segments:[usage]});await expect(reply).toHaveAttribute('data-task-phase','paused');await expect(reply).toHaveAttribute('data-pending','false');
  await expect(reply.locator('.assistantUsageFooter_07S1Yg')).toContainText('987');await expect(reply.locator('[data-task-segment=a]')).toHaveCount(1);
  await fact(43,null,'running');await emit({type,...first,taskView:{...v,phase:'running',viewRevision:2000001,executionAliases:['run-1','run-2']}});await emit(pause);
  await expect(reply).toHaveAttribute('data-task-phase','running');expect(issues).toEqual([]);
});

test('Z13 rebuild on the same panel keeps focus, scroll and keyboard navigation',async({page},info)=>{
  const {chat,issues}=await openProbe(page,320,'tauri');await expect(page.locator('output')).toContainText('Ready');
  const emit=m=>page.evaluate(m=>probe.wire.deliver(m),m);
  const flow=structuredClone(samples.messages.flowStatus);flow.snapshot.queueId='probe-main';delete flow.snapshot.continuation.remainingMs;
  await emit(flow);
  const snapshot={...samples.messages.nativeTodos.snapshot,projectId:'probe',queueId:'probe-main'};
  const rows=Array.from({length:16},(_,i)=>({status:['pending','completed','in_progress'][i%3],content:'Aufgabe '+i+' '+ 'lange-Beschreibung-'.repeat(6)}));
  const publish=(revision,rebuild,todos=rows)=>emit({type:'nativeTodos/snapshot',snapshot:{...snapshot,revision,todos,...(rebuild?{rebuild}:{})}});
  await publish(87,0);
  const panel=chat.locator('[data-role=claude-todo-panel]'),header=panel.locator('button'),cc=chat.locator('[data-role=task-flow-todo-panel] button');
  const list=panel.locator('[role=list]');await list.evaluate(el=>{el.scrollTop=48;});
  await cc.focus();await page.keyboard.press('Tab');
  const ordinary=await chat.locator('body').evaluate(el=>el.ownerDocument.activeElement?.tagName);
  const mod=info.project.name==='webkit'?'Alt+':'';
  await cc.focus();await page.keyboard.press(mod+'Tab');await expect(header).toBeFocused();
  await page.keyboard.press('Shift+'+mod+'Tab');await expect(cc).toBeFocused();await header.focus();
  await publish(1,4);await publish(999,3,[]);await publish(1000,0,[]);
  await expect(header).toBeFocused();expect(await list.evaluate(el=>el.scrollTop)).toBe(48);
  const icons=await list.locator('[role=img]').evaluateAll(nodes=>nodes.map(n=>n.getAttribute('aria-label')));
  expect(icons.every(Boolean)).toBe(true);expect(new Set(icons).size).toBe(3);
  await header.press('Space');await expect(header).toHaveAttribute('aria-expanded','false');await publish(2,4);
  await expect(header).toBeFocused();await expect(header).toHaveAttribute('aria-expanded','false');await header.press('Enter');
  await expect(header).toHaveAttribute('aria-expanded','true');await publish(1,5,[]);await publish(2000,4);
  await expect(panel).toHaveCount(0);await expect(cc).toBeVisible();
  console.log('Z13 keyboard',info.project.name,{ordinary,mod,scroll:48,icons:new Set(icons).size});expect(issues).toEqual([]);
});

test('Z10 clear is permanent and independent from scoped native todos', async ({page},info)=>{
  test.setTimeout(80000);
  const {chat,issues}=await openProbe(page,760,'tauri');
  await expect(page.locator('output')).toContainText('Ready');
  const emit=m=>page.evaluate(m=>probe.wire.deliver(m),m);
  const baseline=await page.evaluate(()=>probe.traffic.length);
  const names={'zh-cn':'已清除','zh-tw':'已清除',en:'Cleared',ja:'クリア済み',ko:'삭제됨',fr:'Effacé',de:'Entfernt'};
  const {type,...row}=structuredClone(samples.messages.cleared);
  row.role='assistant';row.taskView.projectId='probe';row.taskView.queueId='probe-main';
  const pending={...row,pending:true,taskView:{...row.taskView,phase:'betweenSteps',viewRevision:1999999}};
  await emit({type:'message/append',message:pending});
  const reply=chat.locator('[data-id=cli-reply-run-1]');
  await expect(reply).toHaveAttribute('data-task-phase','betweenSteps');
  await emit({type,...row});
  await expect(reply).toHaveAttribute('data-task-phase','cleared');
  await emit({type,...pending});
  await emit({type:'session/init',historyOnly:true,replace:true,messages:[pending]});
  await emit({type,...pending,taskView:{...pending.taskView,viewRevision:3000001}});
  await expect(reply).toHaveAttribute('data-task-phase','cleared');
  await expect(reply).toContainText('原回复');await expect(reply.locator('[data-final-part],.task-final-copy')).toHaveCount(0);
  // Replaying session/init refreshes the existing image list once. Count it
  // separately from the subsequent display-only interactions.
  expect(await page.evaluate(n=>probe.traffic.slice(n).filter(t=>/^(queue|user|taskFlow|askUser|imageGeneration)\//.test(t.type)).map(t=>t.type),baseline)).toEqual(['imageGeneration/tasksList']);
  const displayStart=await page.evaluate(()=>probe.traffic.length);
  const panel=chat.locator('[data-role=claude-todo-panel]'),cc=chat.locator('[data-role=task-flow-todo-panel]');
  const hdr=panel.locator('button'), flow=cc.locator('button');
  const snap={...samples.messages.nativeTodos.snapshot,projectId:'probe',queueId:'probe-main'};
  const send=(revision,todos,extra={})=>emit({type:'nativeTodos/snapshot',snapshot:{...snap,revision,todos,...extra}});
  const todo=[{content:'已核对',status:'completed'},{content:'进度',status:'in_progress',activeForm:'<b>核对</b> '+ 'L'.repeat(460)},{content:'等待',status:'pending'}];
  const f=structuredClone(samples.messages.flowStatus);f.snapshot.queueId='probe-main';f.snapshot.itemId='another';f.snapshot.workflow.tasks[1].title='Lang-'.repeat(55);delete f.snapshot.continuation.remainingMs;
  await emit(f);await send(1,todo);await expect(panel).toContainText('1/3');await expect(cc).toContainText('1/3');
  await expect(panel.locator('b')).toHaveCount(0);await expect(panel).toContainText('<b>核对</b>');
  await hdr.hover();await hdr.press('Space');await expect(hdr).toBeFocused();await expect(hdr).toHaveAttribute('aria-expanded','false');
  await flow.press('Enter');await expect(flow).toBeFocused();await expect(flow).toHaveAttribute('aria-expanded','true');
  await expect(hdr).toHaveAttribute('aria-expanded','false');await hdr.press('Enter');await expect(hdr).toHaveAttribute('aria-expanded','true');
  const input=chat.locator('[data-role=composer]');await input.fill('选区与草稿不变');await input.evaluate(el=>{window.z10input=el;el.setSelectionRange(1,4);el.dispatchEvent(new CompositionEvent('compositionstart',{bubbles:true}));});
  await send(2,todo,{truncated:true});await send(1,[]);await send(3,[],{queueId:'foreign'});
  await expect(panel).toContainText('1/3');await expect(input).toBeFocused();
  expect(await input.evaluate(el=>[el===window.z10input,el.selectionStart,el.selectionEnd])).toEqual([true,1,4]);
  await input.evaluate(el=>el.dispatchEvent(new CompositionEvent('compositionend',{bubbles:true})));
  let count=0,overflow=0;
  for(const width of [320,760])for(const theme of ['light','dark']) {
    await page.setViewportSize({width,height:850});
    if(await chat.locator('html').getAttribute('data-theme')!==theme)await page.locator('#theme').click();
    await expect(chat.locator('html')).toHaveAttribute('data-theme',theme);
    for(const [language,word] of Object.entries(names)) {
      await emit({type:'i18n/update',language});await expect(reply).toContainText(word);
      await expect(hdr).toHaveAccessibleName(/.+/);await expect(flow).toHaveAccessibleName(/.+/);
      await expect(hdr).toBeInViewport();await expect(flow).toBeInViewport();await expect(input).toBeInViewport();
      await expect(hdr).toHaveAttribute('aria-expanded','true');await expect(flow).toHaveAttribute('aria-expanded','true');
      const dims=await panel.evaluate(el=>{const v=el.closest('[data-chat-view]');return [v.clientWidth,...[v,el,el.querySelector('button'),el.querySelector('[role=list]'),v.querySelector('[data-role=task-flow-todo-panel]')].map(e=>e.scrollWidth-e.clientWidth)];});
      expect(dims[0]).toBe(width);overflow=Math.max(overflow,...dims.slice(1));expect(overflow).toBeLessThanOrEqual(1);count++;
      // WebKit's screenshot helper inserts an inline stylesheet, disallowed by the probe CSP.
      // Run the same layout assertions in both engines without modifying the policy.
      if(info.project.name==='chromium' && ((language==='de'&&width===320)||(language==='zh-cn'&&width===760)))await page.screenshot({path:info.outputPath(`todos-${width}-${theme}-${language}.png`)});
    }
  }
  if(info.project.name==='chromium'){
    await page.emulateMedia({forcedColors:'active'});await hdr.focus();await expect(hdr).toBeFocused();await expect(hdr).toBeVisible();
    await page.screenshot({path:info.outputPath('todos-contrast.png')});
  }
  await emit({type:'taskFlow/status',snapshot:null});await expect(cc).toHaveCount(0);await expect(panel).toContainText('1/3');
  await send(3,todo.map(t=>({...t,status:'completed'})));await expect(panel).toContainText('3/3');
  await send(4,[]);await send(3,todo);await expect(panel).toHaveCount(0);await expect(input).toHaveValue('选区与草稿不变');
  await expect(reply).toHaveAttribute('data-task-phase','cleared');
  expect(await page.evaluate(n=>probe.traffic.slice(n).filter(t=>/^(queue|user|taskFlow|askUser|imageGeneration)\//.test(t.type)),displayStart)).toEqual([]);
  console.log('Z10 matrix',info.project.name,{count,overflow});expect(issues).toEqual([]);
});


test('Z16 mixed ordered gaps with legacy turns, remount subset and retained text',async({page})=>{
  const {chat,issues}=await openProbe(page,320,'tauri');await expect(page.locator('output')).toContainText('Ready');
  const emit=m=>page.evaluate(m=>probe.wire.deliver(m),m);
  const {type,...patch}=structuredClone(samples.messages.middleClear);
  const gaps={format:1,start:3,entries:[{ordinal:4,executionId:'run-2'},{ordinal:6,executionId:'run-4'},{ordinal:8,executionId:'run-6'}]};
  const aliases=['run-1','run-3','run-5'];
  const base={...patch.taskView,projectId:'probe',queueId:'probe-main',executionAliases:aliases,clearGaps:gaps,viewRevision:9000000};
  const text=executionId=>({id:`part-${executionId}`,executionId,kind:'text',text:`body-${executionId}`});
  const retained=aliases.map(text), liveIds=['run-1','run-3','run-4','run-5','run-6'];
  const {clearGaps,...prior}=base;
  const old={...patch,role:'assistant',segments:liveIds.map(text),taskView:{...prior,executionAliases:liveIds,phase:'paused',viewRevision:8999999}};
  await emit({type:'message/append',message:old});
  const row=chat.locator('[data-id=cli-reply-run-1]');await expect(row).toContainText('body-run-4');
  const clear={type,...patch,taskView:base,segments:retained};
  for(const wrong of [{taskView:{...base,clearGaps:{...gaps,entries:gaps.entries.map((e,i)=>i===1?{...e,executionId:'other'}:e)}}},
      {historyOnly:false},{segments:retained.slice(1)},{segments:[...retained].reverse()},{taskView:{...base,itemId:'foreign'}},
      {taskView:{...base,executionAliases:['run-1','run-5','run-3']}}]) {
    await emit({...clear,...wrong});await expect(row).toHaveAttribute('data-task-phase','paused');
  }
  await emit(clear);await expect(row).toHaveAttribute('data-task-phase','cleared');
  await emit({type,...old});await expect(row).toHaveAttribute('data-execution-aliases',aliases.join(' '));
  await expect(row).not.toContainText('body-run-4');await expect(row).toContainText('body-run-5');expect(issues).toEqual([]);
});

test('Z16 linked review and pause ignore stale queue, foreign claim and late init',async({page})=>{
  const {chat,issues}=await openProbe(page,760,'tauri');await expect(page.locator('output')).toContainText('Ready');
  const emit=m=>page.evaluate(m=>probe.wire.deliver(m),m);
  const {type,...body}=structuredClone(samples.messages.taskSummary);
  const v={...body.taskView,projectId:'probe',queueId:'probe-main',viewRevision:1999999,phase:'betweenSteps'};
  const old={...body,role:'assistant',pending:true,taskView:v};
  const fact=(version,waiting)=>emit({type:'queue/snapshot',snapshot:{queueId:'probe-main',generation:3,version,paused:waiting?'manual':'unknown',items:[{itemId:'i',revision:3,state:waiting?'waiting':'unknown',executionId:waiting?undefined:'run-2',displayAnchor:v.anchorId,displayTurn:2,text:'step',attachments:[]}]}});
  await emit({type:'message/append',message:old});
  const row=chat.locator('[data-id=cli-reply-run-1]');
  const proof=samples.messages.linkedReview.taskView.phaseLink;
  const patch=(phase,phaseVersion,change={})=>emit({type,...body,pending:false,historyOnly:true,segments:[],taskView:{...v,phase,phaseVersion,phaseLink:{...proof,...change}}});
  await fact(50,false);
  for(const [version,change] of [[51,{}],[50,{generation:4}],[50,{executionId:'other'}],[50,{turn:3}]]) {
    await patch('review',version,change);await expect(row).toHaveAttribute('data-task-phase','betweenSteps');
  }
  await patch('review',50);await expect(row).toHaveAttribute('data-task-phase','review');
  await fact(51,true);await patch('paused',51,{executionId:'other'});await expect(row).toHaveAttribute('data-task-phase','review');
  await patch('paused',51);await emit({type:'session/init',replace:true,historyOnly:true,messages:[old]});
  await expect(row).toHaveAttribute('data-task-phase','paused');await expect(row).toHaveAttribute('data-pending','false');
  await expect(row.locator('[data-task-segment=a]')).toHaveCount(1);expect(issues).toEqual([]);
});
