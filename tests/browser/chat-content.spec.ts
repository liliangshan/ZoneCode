import { expect, test, type Locator, type Page } from '@playwright/test';
import { languages } from '../../src/i18n/index.ts';
import { desktop } from './executionDesktop';
import { riverPng } from './riverPng';
import { linkLayout, linkSample } from './inlineLinks';
import {boundaryText,checkLiteralBoundaries,checkExampleDraft,checkExamples,checkProse,complete,copyExample,exampleOffsets,exampleRows,exampleSegments,exampleUser,partial,selectExample} from './tickExamples';
import {address,expectedMarks,expectedUser,layoutSegments,layoutStage,layoutUser,literalRows,longLine,markdownCases,
  markdownReport,punctuationRows,scanReport,tickLayout,userReport,userRows} from './tickLinks';

test.use({ serviceWorkers: 'block', screenshot: 'off' });

const url = 'https://docs.invalid/a_(b)?one=1&two=2';
const inline = `x < y && 'a' !== "b"`;
const code = `const label = '<span> & "sample"';\n// ${'abcdefgh '.repeat(32)}`;
const sample = ['### Markdown', '**Bold** *Italic* ~~Removed~~ `sample`',
  '- [Notes](docs/notes.md#L2-L4) · [Guide](https://docs.invalid/guide)',
  '', '```ts', code, '```'].join('\n');
const diff = '@@ -1 +1 @@\n- color: blue\n+ color: green';
const literals = ['[note](notes:chapter)', '[other](//files.invalid/index)', '[local](file:///sample.txt)',
  '[outside](../sample.txt)', '[fragment](#part)', '[range](docs/file.md#L5-L2)', '[empty]()',
  '[quoted](https://docs.invalid/"sample")', '[space](https://docs.invalid/a b)',
  '[unknown](broken%20name)', '![chart](https://images.invalid/chart.png)', '![local](z28-image.png)',
  '[plain](data:text/plain,abc)', '[other](ftp://files.invalid/)', '[drive](D:/docs/file.md)',
  '[part](docs/../file.md)', '[line](docs/file.md#L0)', '[file](/docs/file.md)', '[ambiguous](not a file)'];
const text = literals.join(' ');

// Count attempted loads before the network. Keep only counters/booleans across the frame boundary.
async function setup(page: Page, base: string, language = 'zh-cn') {
  const traffic = { external: 0, images: 0, popup: 0 };
  await page.context().route('**/*', route => {
    const target = new URL(route.request().url());
    if (target.origin !== new URL(base).origin) traffic.external++;
    else if (target.pathname.endsWith('/z28-image.png')) traffic.images++;
    else return route.continue();
    return route.abort();
  });
  page.on('popup', () => { traffic.popup++; });
  await page.addInitScript(() => {
    if (window === top) return;
    const stats = { files: 0, exact: 0, copies: 0, previews: 0, links: 0 };
    Reflect.set(window, 'actions', stats);
    Object.defineProperty(window, 'startChat', { configurable: true, set(start) {
      Object.defineProperty(window, 'startChat', { value: (host: any, ...rest: unknown[]) => {
        const post = host.postMessage;
        host.postMessage = (m: any) => {
          if (m.type === 'file/open') {
            stats.files++;
            if (m.markdown && m.path === 'docs/notes.md' && m.line === 2 && m.endLine === 4) stats.exact++;
          }
          if (m.type === 'clipboard/write') stats.copies++;
          if (m.type === 'imageGeneration/imageOpen') stats.previews++;
          post(m);
        };
        const renderer = start(host, ...rest);
        Reflect.set(window, 'emitSample', renderer.receive);
        return renderer;
      }});
    }});
    // Observe the allowed web-link default but never follow it, even in the baseline renderer.
    window.addEventListener('click', event => {
      const anchor = event.target instanceof Element && event.target.closest('a[href]');
      if (anchor && /^https?:/i.test(anchor.getAttribute('href') || '')) {
        if (!event.defaultPrevented) stats.links++;
        event.preventDefault();
      }
    });
  });
  const app = await desktop(page, language);
  const actions = () => app.chat.locator('html').evaluate(el => Reflect.get(el.ownerDocument.defaultView!, 'actions'));
  const copied = async (value: string) => expect.poll(() => page.evaluate(value => Reflect.get(window, 'probe').copied === value, value)).toBe(true);
  async function remount() {
    await page.locator('[data-area=parallel]').click();
    await expect(app.chat.locator('[data-role=assistant]')).toHaveCount(0);
    await expect(app.chat.locator('[data-chat-view]')).toBeVisible();
    await page.locator('[data-area=main]').click();
    await expect(app.chat.locator('[data-role=assistant]')).toHaveCount(1);
  }
  async function history(segments: object[], user = '') {
    await page.evaluate(({ segments, user }) => {
      const api = Reflect.get(window, '__TAURI_INTERNALS__'), original = api.invoke;
      api.invoke = async (command: string, args: any) => {
        const result = await original(command, args);
        if (command !== 'load_area' || args.chatArea !== 'main') return result;
        const messages = [{ id: 'sample', role: 'assistant', createdAt: 1, segments }];
        if (user) messages.unshift({ id: 'sample-user', role: 'user', createdAt: 1, segments: [{ kind: 'text', text: user }] });
        return { ...result, messages };
      };
    }, { segments, user });
    await remount();
  }
  async function isolated(expected: string[]) {
    if (traffic.external || traffic.images || traffic.popup) console.log('Z28:' + JSON.stringify(traffic));
    expect.soft(traffic).toEqual({ external: 0, images: 0, popup: 0 });
    expect(app.errors.length).toBe(0);
    expect(await page.evaluate(cmds => JSON.stringify(Reflect.get(window, 'probe').calls.map((c: any) => c.command)) === JSON.stringify(cmds), expected)).toBe(true);
    expect(page.frames().length).toBe(2);
    expect(new URL(page.frames()[1]!.url()).pathname).toBe('/chat/index.html');
  }
  return { ...app, actions, copied, remount, history, isolated, reply: app.chat.locator('[data-role=assistant]') };
}

for (const language of Object.keys(languages)) test(`Z28 Markdown, Diff and long code reference ${language}`, async ({ page, baseURL }, info) => {
  const { chat, input, history, reply, isolated } = await setup(page, baseURL!, language);
  await history([{ kind: 'text', id: 'body', text: sample }, { kind: 'diff', id: 'diff', text: diff },
    { kind: 'text', id: 'tail', text: '### ' + 'LongTitle'.repeat(12) }]);
  await expect(chat.locator('html')).toHaveAttribute('lang', language);
  await expect(reply.locator('strong, em, del, code.inlineCode_-a7MRw')).toHaveCount(4);
  await expect(reply.locator('li a')).toHaveCount(2);
  expect(await reply.locator('pre > span').evaluateAll((els, value) => els.map(e => e.textContent).join('') === value + '\n', diff)).toBe(true);
  const block = reply.locator('.chat-code-block'), button = block.locator('button');
  expect(await block.locator('pre > code').evaluate((el, value) => el.textContent === value, code)).toBe(true);
  await input.fill('draft');
  await input.evaluate((el: HTMLTextAreaElement) => el.setSelectionRange(1, 3));
  for (const width of [320, 760]) for (const theme of ['light', 'dark'] as const) {
    await page.setViewportSize({ width: width === 320 ? width : width + 550, height: 980 });
    await page.emulateMedia({ colorScheme: theme });
    await expect(chat.locator('html')).toHaveAttribute('data-theme', theme);
    await expect.poll(() => chat.locator('[data-chat-view]').evaluate(el => el.clientWidth)).toBe(width);
    await button.hover();
    await expect(button).toBeInViewport({ ratio: 1 });
    const metrics = await reply.evaluate(el => {
      const doc = el.ownerDocument, p = el.querySelector('p')!, pre = el.querySelector('pre')!, h = el.querySelector('h3')!;
      const style = getComputedStyle(p);
      return { overflow: Math.max(...[doc.documentElement, doc.querySelector('[data-chat-view]')!, doc.querySelector('[data-role=messages]')!, el, el.querySelector('h3:last-child')!, el.querySelector('.chat-code-block')!].map(n => n.scrollWidth - n.clientWidth)),
        size: style.fontSize, line: style.lineHeight, margin: style.marginBottom, pad: getComputedStyle(pre).padding,
        align: Math.round(p.getBoundingClientRect().left - h.getBoundingClientRect().left), scroll: pre.scrollWidth > pre.clientWidth && getComputedStyle(pre).overflowX === 'auto' };
    });
    const example = language === 'zh-cn' && (width === 320 ? theme === 'light' : theme === 'dark');
    console.log('Z28:' + JSON.stringify({example, width, theme, ...metrics}));
    if (example) await reply.screenshot({ path: info.outputPath(`z28-${width}.png`), animations: 'disabled' });
    expect.soft(metrics.overflow).toBeLessThanOrEqual(1);
    expect(metrics.scroll).toBe(true);
    expect(metrics.align).toBe(0);
  }
  expect(await input.evaluate((el: HTMLTextAreaElement) => el.value === 'draft' && el.selectionStart === 1 && el.selectionEnd === 3)).toBe(true);
  await isolated([]);
});

async function plain(node: Locator, value: string) {
  const checks = await node.evaluate((el, value) => ({ literal: el.textContent === value,
    controls: el.querySelectorAll('a, img, button, [role=link], [data-copy]').length }), value);
  expect.soft(checks).toEqual({ literal: true, controls: 0 });
  if (!checks.controls) await node.click();
}

test('Z28 split stream, completed reply and replay retain only approved actions', async ({ page, baseURL, browserName }) => {
  const { reply, push, submit, input, actions, copied, isolated, remount, stop } = await setup(page, baseURL!);
  await submit(); await input.fill('draft');
  const md = reply.locator('.markdownRoot_07S1Yg');
  const first = '![chart](https://images.invalid/';
  await push({ type: 'text', segment: 0, delta: first });
  await expect(md.locator('p')).toHaveCount(1);
  await plain(md.locator('p'), first);
  const raw = '![chart](https://images.invalid/chart.png)';
  await push({ type: 'text', segment: 0, delta: 'chart.png)\n[Notes](docs/notes.md#L2' });
  await expect(md.locator('p')).toHaveCount(2);
  await plain(md.locator('p').first(), raw);
  const unfinished = '`[link](docs/sample.ts)';
  await push({ type: 'text', segment: 0, delta: `-L4)\n[Guide](${url})\n${unfinished}` });
  await expect(md.locator('p')).toHaveCount(4);
  await plain(md.locator('p').last(), unfinished);
  await push({ type: 'text', segment: 0, delta: `\` \`${inline}\`\n\`\`\`ts\n${code}\n\`\`\`\n${text}` });
  await expect(md.locator('p')).toHaveCount(5);
  await push({ type: 'usage', input: 3, output: 2, cached: 0, cacheWrite: null });
  await push({ type: 'terminal', outcome: 'succeeded' });
  await expect(stop).toHaveCount(0);
  for (const replay of [false, true]) {
    if (replay) await remount();
    await expect(md.locator('p')).toHaveCount(5);
    await plain(md.locator('p').first(), raw);
    await plain(md.locator('p').last(), text);
    expect(await actions()).toEqual({ files: 0, exact: 0, previews: 0, copies: 0, links: 0 });
    const file = md.locator('p').nth(1).locator('a'), web = md.locator('p').nth(2).locator('a');
    expect.soft(await file.evaluate(el => !el.hasAttribute('href') && el.tabIndex === 0 && el.getAttribute('role') === 'link')).toBe(true);
    expect.soft(await web.evaluate((el, url) => el.getAttribute('href') === url && el.getAttribute('target') === '_blank' && el.getAttribute('rel') === 'noopener noreferrer', url)).toBe(true);
    const tab = browserName === 'webkit' ? 'Alt+Tab' : 'Tab';
    await file.focus(); await page.keyboard.press(tab); await expect(web).toBeFocused();
    await page.keyboard.press('Shift+' + tab); await expect(file).toBeFocused();
    await file.press('Enter'); await web.click();
    await expect(md.locator('code[data-copy]')).toHaveCount(2);
    const line = md.locator('code[data-copy]').last();
    await line.hover(); await line.click(); await copied(inline);
    await md.locator('.chat-code-block button').press('Space'); await copied(code);
    expect(await actions()).toEqual({ files: 1, exact: 1, previews: 0, copies: 2, links: 1 });
    expect(await input.evaluate((el: HTMLTextAreaElement) => el.value === 'draft')).toBe(true);
    await isolated(['submit_execution', 'watch_execution']);
  }
});

test('Z28 full messages, bare link punctuation and non-authorizing image references', async ({ page, baseURL }) => {
  const { reply, chat, history, remount, actions, isolated, copied } = await setup(page, baseURL!);
  const phrase = `"${url}"，'www.docs.invalid'。`;
  const literal = '<tag> "plain" & \'text\'';
  await history([{ kind: 'text', id: 'body', text: [phrase, literal, `\`${url}\``, `- ${text}`].join('\n') },
    { kind: 'image', id: 'missing', imageUrl: 'z28-image.png', alt: 'unavailable' },
    { kind: 'image', id: 'raw', imageUrl: await riverPng(page), alt: 'not authorized' },
    { kind: 'fileRef', filePath: 'notes:chapter', text: 'unknown' },
    { kind: 'fileRef', filePath: 'docs/sample.ts', text: 'source' },
    { kind: 'code', language: 'js', text: code }], phrase);
  for (const replay of [false, true]) {
    if (replay) await remount();
    for (const node of [chat.locator('[data-role=user] .userMessage_07S1Yg'), reply.locator('p').first()]) {
      expect.soft(await node.evaluate((el, { phrase, url }) => {
        const links = Array.from(el.querySelectorAll('a'));
        return el.textContent === phrase && links.length === 2 && links[0]?.getAttribute('href') === url && links[1]?.hostname === 'www.docs.invalid' &&
          links.every(a => a.target === '_blank' && a.rel === 'noopener noreferrer' && !a.hasAttribute('data-copy'));
      }, { phrase, url })).toBe(true);
    }
    await plain(reply.locator('p').nth(1), literal);
    await plain(reply.locator('li'), text);
    const codeLink = reply.locator('p a > code');
    await expect(codeLink).toHaveCount(1); await codeLink.click();
    expect.soft(await reply.locator('img').count()).toBe(0);
    expect.soft(await reply.locator('.file-ref').count()).toBe(1);
    expect(await actions()).toEqual({ files: 0, exact: 0, previews: 0, copies: 0, links: 1 });
    await reply.locator('.file-ref').last().click();
    await reply.locator('.chat-code-block button').click(); await copied(code);
    expect(await actions()).toMatchObject({files: 1, copies: 1});
    await isolated([]);
  }
});

test('Z28 one-shot append and replacement keep links scoped to the current segment', async ({ page, baseURL }) => {
  const { chat, reply, actions, isolated } = await setup(page, baseURL!);
  const extra = '[relative](./docs/note(1).md#L3) [Web](http://docs.invalid/start)';
  const mixed = '__Title__ _note_ snake_case **`code`**';
  const unsupported = 'ftp://www.files.invalid/ //www.files.invalid/';
  const split = '`[archive](docs/readme.md)` and `https://docs.invalid/"one"`';
  const file = { kind: 'fileRef', id: 'ref', filePath: 'src/readme.md', text: 'file' };
  const absent = { kind: 'fileRef', id: 'absent', filePath: 'docs/picture.png', generatedImage: {} };
  await chat.locator('html').evaluate((el, { mixed, extra, file, unsupported, split, absent }) => {
    Reflect.get(el.ownerDocument.defaultView!, 'emitSample')({ type: 'message/append', message: {
      role: 'assistant', id: 'sample', segments: [{ kind: 'text', id: 'body', text: [mixed, extra, split, unsupported].join('\n') }, file, absent],
    }});
  }, { mixed, extra, file, unsupported, split, absent });
  await expect(reply.locator('strong, em')).toHaveCount(3);
  await expect(reply.locator('strong code[data-copy]')).toHaveCount(1);
  await expect(reply.locator('p').nth(1).locator('a')).toHaveCount(2);
  await expect(reply.locator('p').nth(2).locator('code[data-copy]')).toHaveCount(2);
  await expect(reply.locator('p').nth(2).locator('a')).toHaveCount(0);
  await plain(reply.locator('p').last(), unsupported);
  expect.soft(await reply.locator('button.file-ref').count()).toBe(1);
  await chat.locator('html').evaluate((el, file) => {
    Reflect.get(el.ownerDocument.defaultView!, 'emitSample')({type: 'message/patch', id: 'sample', segments: [file]});
  }, { ...file, filePath: '../readme.md' });
  expect(await reply.locator('button.file-ref').count()).toBe(0);
  expect(await actions()).toEqual({ files: 0, exact: 0, previews: 0, copies: 0, links: 0 });
  await isolated([]);
});

const marked = [
  `**${url}**`, '__https://docs.invalid/a_b__', '~~www.docs.invalid/path~~',
  '*https://docs.invalid/a*', '_https://docs.invalid/b_', '**See https://docs.invalid/guide**.',
].join(' · ');
const punctuation = `(https://docs.invalid/a_(b)). [https://docs.invalid/c] {https://docs.invalid/d}，` +
  `https://docs.invalid/e* 【https://docs.invalid/f】 https://docs.invalid/query?k[]=one`;

async function checkMarked(root: Locator) {
  const paragraph = root.locator('p').first();
  expect.soft(await paragraph.locator('a').evaluateAll(links => links.map(a => [a.parentElement?.localName, a.getAttribute('href')]))).toEqual([
    ['strong', url], ['strong', 'https://docs.invalid/a_b'], ['del', 'https://www.docs.invalid/path'],
    ['em', 'https://docs.invalid/a'], ['em', 'https://docs.invalid/b'], ['strong', 'https://docs.invalid/guide'],
  ]);
  expect.soft(await paragraph.textContent()).toBe(marked.replace(/\*+|~~|__|_(?=https| ·)/g, ''));
  const next = root.locator('p').nth(1);
  expect.soft(await next.textContent()).toBe(punctuation);
  expect.soft(await next.locator('a').evaluateAll(nodes => nodes.map(n => n.getAttribute('href'))))
    .toEqual(['a_(b)', 'c', 'd', 'e', 'f', 'query?k[]=one'].map(path => 'https://docs.invalid/' + path));
}

test('Z28 R-M2 emphasis and closing punctuation preserve both the URL and surrounding text', async ({page, baseURL}, info) => {
  const {chat, reply, actions, history, isolated} = await setup(page, baseURL!);
  const long = 'https://docs.invalid/' + 'long-text-'.repeat(12);
  await history([{kind: 'text', id: 'body', text: [marked, punctuation, `**${long}**`,
    'ftp://www.docs.invalid/ //www.docs.invalid/ src/www.docs.invalid', '- **https://docs.invalid/list**'].join('\n')}]);
  await checkMarked(reply);
  await plain(reply.locator('p').nth(3), 'ftp://www.docs.invalid/ //www.docs.invalid/ src/www.docs.invalid');
  expect.soft(await reply.locator('li strong a').count()).toBe(1);
  const link = reply.locator('p').nth(2).locator('strong a');
  await expect(link).toHaveAttribute('href', long);
  for (const width of [320, 760]) {
    await page.setViewportSize({width: width === 320 ? 320 : 1310, height: 980});
    await page.emulateMedia({colorScheme: width === 320 ? 'light' : 'dark'});
    await expect(chat.locator('html')).toHaveAttribute('data-theme', width === 320 ? 'light' : 'dark');
    await expect.poll(() => chat.locator('[data-chat-view]').evaluate(el => el.clientWidth)).toBe(width);
    await link.hover(); await link.focus(); await expect(link).toBeFocused();
    expect(await reply.evaluate(el => Math.max(...[el, el.ownerDocument.documentElement, el.closest('[data-role=messages]')!]
      .map(n => n.scrollWidth - n.clientWidth)))).toBeLessThanOrEqual(1);
    await info.attach(`rm2-links-${width}.png`, {contentType: 'image/png', body: await reply.screenshot({animations: 'disabled'})});
  }
  expect(await actions()).toEqual({ files: 0, exact: 0, previews: 0, copies: 0, links: 0 });
  await link.press('Enter'); expect((await actions()).links).toBe(1);
  await isolated([]);
});

const orphan = 'literal ]( then [real](https://docs.invalid/real) and **later**';
const titled = `[<em>Guide</em>](${url} "Read (first) & <more>") [Notes](docs/notes.md#L2-L4 'Project file')`;
const rejected = ['![chart](https://images.invalid/chart.png "image")', '![local](z28-image.png "image")',
  '[bad](https://docs.invalid/a b "title")', '[bad](https://docs.invalid/a "title" extra)',
  '[bad](https://docs.invalid/a"title")', '[bad](../sample.txt "file")', '[bad](file:///sample.txt "file")',
  '[bad](//docs.invalid/title "title")', '[bad](notes:chapter "file")'].join(' ');

async function checkTitles(root: Locator) {
  const first = root.locator('p').first(), second = root.locator('p').nth(1);
  expect.soft(await first.textContent()).toBe('<em>Guide</em> Notes');
  expect.soft(await first.locator('a').evaluateAll(nodes => nodes.map(n => [n.textContent, n.getAttribute('href'), n.getAttribute('title'), n.childElementCount])))
    .toEqual([['<em>Guide</em>', url, 'Read (first) & <more>', 0], ['Notes', null, 'Project file', 0]]);
  expect.soft(await second.textContent()).toBe('literal ]( then real and later');
  expect.soft(await second.locator('a').count()).toBe(1);
  expect.soft(await second.locator('strong').allTextContents()).toEqual(['later']);
  expect.soft(await root.locator('img, iframe, a a').count()).toBe(0);
  await plain(root.locator('p').nth(2), rejected);
}

test('Z28 R-M2 titles and orphan delimiters survive split text, completion and history', async ({page, baseURL}) => {
  const {reply, submit, push, stop, remount, actions, isolated} = await setup(page, baseURL!);
  await submit();
  const partial = titled.slice(0, titled.indexOf('first'));
  await push({type: 'text', segment: 0, delta: partial});
  await expect(reply.locator('p')).toHaveCount(1);
  await plain(reply.locator('p'), partial);
  const unfinished = '![still loading](https://images.invalid/chart.png "pending';
  await push({type: 'text', segment: 0, delta: [titled.slice(partial.length), orphan, rejected, unfinished].join('\n')});
  for (const stage of ['live', 'complete', 'replay']) {
    if (stage === 'complete') {
      await push({type: 'usage', input: 3, output: 2, cached: 0, cacheWrite: null});
      await push({type: 'terminal', outcome: 'succeeded'}); await expect(stop).toHaveCount(0);
    }
    if (stage === 'replay') await remount();
    await expect(reply.locator('p')).toHaveCount(4);
    await checkTitles(reply);
    await plain(reply.locator('p').last(), unfinished);
    expect(await actions()).toEqual({files: 0, exact: 0, previews: 0, copies: 0, links: 0});
  }
  const link = reply.locator('a[href]').first();
  await expect(link).toHaveAttribute('target', '_blank'); await expect(link).toHaveAttribute('rel', 'noopener noreferrer');
  await link.hover(); await link.press('Enter');
  await reply.locator('a[role=link]').press('Enter');
  expect(await actions()).toEqual({files: 1, exact: 1, previews: 0, copies: 0, links: 1});
  await isolated(['submit_execution', 'watch_execution']);
});

test('Z28 R-M2 title delimiters do not expose nested destinations or change balanced URL paths', async ({page, baseURL}) => {
  const {reply, history, actions, isolated} = await setup(page, baseURL!);
  const partial = '![chart](https://images.invalid/file.png "pending ) https://images.invalid/next';
  const incomplete = '[note](docs/guide.md "not finished ) **https://docs.invalid/sample**';
  const image = '![<b>alt</b>](https://images.invalid/file.png "read ) [text](docs/note.md)")';
  const escaped = String.raw`[escaped](https://docs.invalid/a_(b) "Note \"A\" ) end")`;
  const parens = '[guide](https://docs.invalid/path_(one) (More info))';
  const path = '[file](docs/read me (2).md)';
  const code = '`[link](https://docs.invalid/guide "title")`';
  await history([{kind:'text', id:'body', text:[partial, incomplete, image, escaped, parens, path, code].join('\n')}]);
  const blocks = reply.locator('p');
  await expect(blocks).toHaveCount(7);
  await plain(blocks.nth(0), partial); await plain(blocks.nth(1), incomplete); await plain(blocks.nth(2), image);
  expect.soft(await blocks.nth(3).locator('a').evaluateAll(nodes => nodes.map(n => [n.getAttribute('href'), n.getAttribute('title')])))
    .toEqual([['https://docs.invalid/a_(b)', 'Note "A" ) end']]);
  expect.soft(await blocks.nth(4).locator('a').evaluateAll(nodes => nodes.map(n => [n.getAttribute('href'), n.getAttribute('title')])))
    .toEqual([['https://docs.invalid/path_(one)', 'More info']]);
  await expect(blocks.nth(5).locator('[role=link]')).toHaveCount(1);
  await expect(blocks.last().locator('code[data-copy]')).toHaveCount(1);
  await expect(blocks.last().locator('a')).toHaveCount(0);
  expect(await actions()).toEqual({files: 0, exact: 0, previews: 0, copies: 0, links: 0});
  await isolated([]);
});

test('Z28 R-M2 expanded tool results share inline rules but failures stay text', async ({page, baseURL}) => {
  const {reply, submit, push, actions, isolated} = await setup(page, baseURL!);
  await submit();
  for (const segment of [0, 1]) {
    const id = String(segment), failed = segment === 1;
    await push({type: 'tool', id, segment, name: 'Read', input: {file_path: failed ? '/fixture/sample.md' : 'docs/sample.md'}});
    const toggle = reply.locator('.toolSummary_ZUQaOA').nth(segment);
    await toggle.hover(); await toggle.press('Space');
    const content = failed ? titled : [marked, punctuation, titled, orphan, rejected].join('\n');
    await push({type: 'toolResult', id, segment, failed, content});
    await expect(toggle).toHaveAttribute('aria-expanded', 'true');
    if (failed) {
      const error = reply.locator('[data-tool-status=failed]');
      await plain(error.locator('.toolResultPre_ZUQaOA'), content);
      await plain(error.locator('.toolBodyFileRow_ZUQaOA .toolBodyRowContent_ZUQaOA'), '/fixture/sample.md');
      continue;
    }
    const result = reply.locator('.toolResultMarkdown_ZUQaOA');
    await expect(result.locator('p')).toHaveCount(5);
    await checkMarked(result);
    expect.soft(await result.locator('a[title]').count()).toBe(2);
    expect.soft(await result.locator('p').nth(3).locator('strong').allTextContents()).toEqual(['later']);
    await plain(result.locator('p').last(), rejected);
    await toggle.press('Enter'); await expect(toggle).toHaveAttribute('aria-expanded', 'false');
  }
  expect(await actions()).toEqual({files: 0, exact: 0, previews: 0, copies: 0, links: 0});
  await isolated(['submit_execution', 'watch_execution']);
});

test('Z28 generated images require a scoped preview and a separate user activation', async ({ page, baseURL }) => {
  const { chat, push, actions, stop, isolated, reply } = await setup(page, baseURL!);
  await page.evaluate(png => {
    const probe = Reflect.get(window, 'probe'), api = Reflect.get(window, '__TAURI_INTERNALS__'), invoke = api.invoke;
    probe.picture = png;
    probe.reads = { thumb: 0, modal: 0, foreign: 0 };
    api.invoke = async (command: string, args: any) => {
      if (command === 'image_open') {
        if (probe.foreignScope) probe.reads.foreign++;
        else if (document.querySelector('dialog.image-preview[open]')) probe.reads.modal++;
        else probe.reads.thumb++;
      }
      const value = await invoke(command, args);
      if (probe.foreignScope && command === 'load_area' && args.chatArea === 'main') {
        value.messages[0].imageResult.scope.queueId = crypto.randomUUID();
      }
      return value;
    };
    probe.deliverImage();
  }, await riverPng(page));
  const preview = chat.locator('[data-role=user] .chat-image-preview');
  const loads = () => page.evaluate(() => Reflect.get(window, 'probe').reads);
  await expect(preview.locator('img')).toBeVisible();
  expect(await preview.locator('img').evaluate(el=>el.getBoundingClientRect().height)).toBeLessThanOrEqual(200);
  await expect(stop).toBeVisible();
  expect(await loads()).toEqual({ thumb: 1, modal: 0, foreign: 0 });
  expect((await actions()).previews).toBe(0);
  await preview.press('Space');
  await expect(page.locator('dialog.image-preview img')).toBeVisible();
  await page.keyboard.press('Escape'); await expect(preview).toBeFocused();
  // Count the renderer action exactly once, separately from the outer React modal's read-only effect.
  expect((await actions()).previews).toBe(1);
  const reads = await loads();
  console.log('Z28:' + JSON.stringify(reads));
  expect(reads.thumb).toBe(1); expect(reads.foreign).toBe(0);
  expect([1, 2]).toContain(reads.modal); // development StrictMode can remount the dialog

  await push({ type: 'text', segment: 0, delta: 'Done' });
  await push({ type: 'usage', input: 1, output: 2, cached: 0, cacheWrite: null });
  await push({ type: 'terminal', outcome: 'succeeded' }); await expect(stop).toHaveCount(0);
  await page.locator('[data-area=parallel]').click(); await expect(reply).toHaveCount(0);
  await page.evaluate(() => { Reflect.get(window, 'probe').foreignScope = true; });
  await page.locator('[data-area=main]').click(); await expect(reply).toHaveCount(1);
  await expect(chat.locator('[data-role=messages] img, .chat-image-file')).toHaveCount(0);
  expect(await loads()).toEqual(reads);
  await isolated(['watch_execution']);
});

test('Z28 tool outputs, error text, explicit copy and authorized raster preview', async ({ page, baseURL }) => {
  const { submit, reply, push, input, actions, copied, isolated, remount, stop } = await setup(page, baseURL!);
  await submit(); await input.fill('draft');
  const png = await riverPng(page);
  await push({ type: 'tool', id: 'one', segment: 0, name: 'Read', input: {file_path: 'docs/chart.png'} });
  const toggle = reply.locator('.toolSummary_ZUQaOA').first();
  await toggle.hover(); await toggle.press('Space');
  await expect(toggle).toHaveAttribute('aria-expanded', 'true');
  await push({ type: 'toolResult', id: 'one', segment: 0, failed: false, content: [
    {type: 'text', text: `**Done**\n${text}`}, {type: 'image', source: { type: 'base64', media_type: 'image/png', data: png.split(',')[1] }}] });
  const result = reply.locator('.toolResultMarkdown_ZUQaOA');
  await expect(result.locator('strong')).toHaveCount(1);
  await plain(result.locator('p').last(), text);
  await push({ type: 'tool', id: 'two', segment: 1, name: 'Read', input: {file_path: 'notes:chapter'} });
  await push({ type: 'toolResult', id: 'two', segment: 1, failed: true, content: text });
  const failed = reply.locator('[data-tool-status=failed]');
  await failed.locator('.toolSummary_ZUQaOA').click();
  await plain(failed.locator('.toolResultPre_ZUQaOA'), text);
  expect.soft(await failed.locator('a, img').count()).toBe(0);
  expect(await actions()).toEqual({ files: 0, exact: 0, previews: 0, copies: 0, links: 0 });
  // Desktop does not handle the extension's file/open request. The path is not a preview token.
  await plain(reply.locator('[data-tool-status=success] .toolBodyFileRow_ZUQaOA .toolBodyRowContent_ZUQaOA'), 'docs/chart.png');
  await expect(reply.locator('.toolFileLink_ZUQaOA')).toHaveCount(0);
  expect((await actions()).files).toBe(0);
  await result.locator('strong').evaluate(el => {
    const selection = el.ownerDocument.getSelection()!;
    selection.selectAllChildren(el); el.dispatchEvent(new Event('copy', { bubbles: true, cancelable: true }));
  });
  await copied('Done');
  expect(await result.evaluate(el => el.ownerDocument.getSelection()?.toString() === 'Done')).toBe(true);
  await result.evaluate(el => el.ownerDocument.getSelection()?.removeAllRanges());
  await toggle.press('Enter'); await expect(toggle).toBeFocused();
  const thumb = reply.locator('.chat-image-preview'); await thumb.hover(); await thumb.press('Enter');
  const dialog = page.locator('dialog.image-preview'); await expect(dialog).toBeVisible();
  expect(await dialog.locator('img').evaluate((el, png) => el.getAttribute('src') === png, png)).toBe(true);
  await page.keyboard.press('Escape'); await expect(dialog).toHaveCount(0);
  await expect(thumb).toBeFocused();
  expect((await actions()).copies).toBe(1);
  await push({ type: 'text', segment: 2, delta: 'Done' });
  await push({ type: 'usage', input: 1, output: 2, cached: 0, cacheWrite: null });
  await push({ type: 'terminal', outcome: 'succeeded' }); await expect(stop).toHaveCount(0);
  await remount(); await expect(reply.locator('img')).toHaveCount(0);
  expect(await input.evaluate((el: HTMLTextAreaElement) => el.value === 'draft')).toBe(true);
  await isolated(['submit_execution', 'watch_execution']);
});

const exampleCode = '[demo](docs/example.md "open';
const prefix = `示例 \`${exampleCode}\` → `;
const labelled = `${prefix}[Notes](docs/notes.md#L2-L4) 与 [Guide](${url})。`;
const explicit = 'https://docs.invalid/a：b、c「d」『e』';
const cjk = '访问：https://a.invalid：详情；https://b.invalid/x、https://c.invalid/y。' +
  `「www.d.invalid/z」『https://e.invalid/u』 **${url}** [标点](${explicit})。`;
const atomic = '![alt](https://images.invalid/x) [外部](../docs/file.md) [拒绝](ftp://www.docs.invalid/)' +
  " [拒绝](notes:chapter '参见：https://docs.invalid/a、https://docs.invalid/b')";
const boundaries = [labelled, cjk, prefix + atomic, prefix + '![alt](https://images.invalid/x',
  prefix + '[未完](https://docs.invalid/a "pending ) https://docs.invalid/b'].join('\n');

async function checkBoundaries(root: Locator, actions: Awaited<ReturnType<typeof setup>>['actions'], stage: string) {
  const rows = root.locator('p');
  await expect(rows).toHaveCount(5);
  const first = rows.first(), next = rows.nth(1);
  const observed = await first.evaluate((el, { exampleCode, url }) => {
    const links = el.querySelectorAll('a');
    return { count: links.length, file: links[0]?.textContent === 'Notes' && !links[0].hasAttribute('href') && links[0].role === 'link',
      web: links[1]?.textContent === 'Guide' && links[1].getAttribute('href') === url,
      code: el.querySelector('code[data-copy]')?.textContent === exampleCode,
      prose: el.textContent === `示例 ${exampleCode} → Notes 与 Guide。` };
  }, { exampleCode, url });
  expect.soft(observed, stage).toEqual({ count: 2, file: true, web: true, code: true, prose: true });
  const targets = ['https://a.invalid', 'https://b.invalid/x', 'https://c.invalid/y', 'www.d.invalid/z', 'https://e.invalid/u', url];
  const found = await next.evaluate((el, { targets, explicit, cjk }) => {
    const nodes = Array.from(el.querySelectorAll('a'));
    const links = [...targets, '标点'].map((label, i) => nodes[i]?.textContent === label &&
      nodes[i].href === new URL(i === targets.length ? explicit : label.startsWith('www.') ? 'https://' + label : label).href);
    return { count: nodes.length, links, bold: nodes[5]?.parentElement?.localName === 'strong',
      prose: el.textContent === cjk.replaceAll('**', '').replace(`[标点](${explicit})`, '标点') };
  }, { targets, explicit, cjk });
  expect.soft(found, stage).toEqual({ count: 7, links: Array(7).fill(true), bold: true, prose: true });
  const protectedRows = await rows.evaluateAll((nodes, expected) => nodes.slice(2).map((el, i) => ({
    literal: el.textContent === expected[i], controls: el.querySelectorAll('a, img, button, [role=link]').length,
    copies: el.querySelectorAll('[data-copy]').length,
  })), boundaries.split('\n').slice(2).map(line => line.replaceAll('`', '')));
  expect.soft(protectedRows, stage).toEqual(Array(3).fill({ literal: true, controls: 0, copies: 1 }));
  const before = await actions();
  if (observed.file) await first.locator('a').first().press('Enter');
  if (observed.web) await first.locator('a').nth(1).click();
  expect.soft(await actions(), stage).toEqual({ files: before.files + 1, exact: before.exact + 1,
    links: before.links + 1, copies: 0, previews: 0 });
}

test('Z45 code sample and CJK targets survive split input, completion and history', async ({page, baseURL}) => {
  const { reply, submit, push, stop, remount, actions, copied, isolated } = await setup(page, baseURL!);
  await submit();
  const first = reply.locator('p').first();
  const cut = labelled.indexOf('` →'), mid = labelled.indexOf('L4'), end = labelled.indexOf(')。');
  await push({ type: 'text', segment: 0, delta: labelled.slice(0, cut) });
  await expect(first).toBeVisible(); await plain(first, labelled.slice(0, cut));
  await push({ type: 'text', segment: 0, delta: labelled.slice(cut, mid) });
  await expect(first.locator('code[data-copy]')).toHaveCount(1);
  expect.soft(await first.locator('a').count()).toBe(0);
  await push({ type: 'text', segment: 0, delta: labelled.slice(mid, end) });
  await expect(first).toContainText('two=2');
  expect.soft(await first.locator('a').evaluateAll(nodes => nodes.map(n => n.getAttribute('role')))).toEqual(['link']);
  await push({ type: 'text', segment: 0, delta: boundaries.slice(end) });
  await checkBoundaries(reply, actions, 'live');
  await push({ type: 'usage', input: 1, output: 2, cached: 0, cacheWrite: null });
  await push({ type: 'terminal', outcome: 'succeeded' }); await expect(stop).toHaveCount(0);
  await checkBoundaries(reply, actions, 'complete');
  await remount(); await checkBoundaries(reply, actions, 'history');
  await first.locator('code').hover(); await first.locator('code').click(); await copied(exampleCode);
  expect(await actions()).toMatchObject({ copies: 1, previews: 0 });
  await isolated(['submit_execution', 'watch_execution']);
});

test('Z45 one-shot reply and expanded Read result use the same inline boundaries', async ({page, baseURL}, info) => {
  const { chat, reply, submit, push, actions, isolated } = await setup(page, baseURL!);
  await chat.locator('html').evaluate((el, text) => Reflect.get(el.ownerDocument.defaultView!, 'emitSample')({
    type: 'message/append', message: { id: 'sample', role: 'assistant', segments: [{ kind: 'text', id: 'body', text }] },
  }), boundaries);
  await checkBoundaries(reply, actions, 'one-shot');
  await submit();
  await push({ type: 'tool', id: 'read', segment: 0, name: 'Read', input: { file_path: 'docs/notes.md' } });
  await push({ type: 'toolResult', id: 'read', segment: 0, failed: false, content: boundaries });
  const toggle = reply.locator('.toolSummary_ZUQaOA');
  await toggle.hover(); await toggle.press('Space'); await expect(toggle).toHaveAttribute('aria-expanded', 'true');
  const result = reply.locator('.toolResultMarkdown_ZUQaOA');
  await expect(result).toBeVisible();
  await result.screenshot({ path: info.outputPath('tool.png'), animations: 'disabled' });
  await checkBoundaries(result, actions, 'Read');
  await toggle.press('Enter'); await expect(toggle).toHaveAttribute('aria-expanded', 'false');
  await isolated(['submit_execution', 'watch_execution']);
});

test('Z45 scanner skips code delimiters without moving offsets or changing escapes', async ({ page, baseURL }) => {
  const { chat, isolated } = await setup(page, baseURL!);
  const result = await chat.locator('html').evaluate(el => {
    const scan = Reflect.get(el.ownerDocument.defaultView!, 'llsScanMarkdownLinks');
    const head = '🌐 `[hidden](docs/path.md)` `]( [ ( )` `[fake](x \'open` ';
    const real = String.raw`[x\]y](docs/a\(1\).md "escaped \"note\"")`;
    const partial = '![partial](https://images.invalid/x';
    const row = head + real + ' ' + partial + '\r\n';
    const open = new Set<number>();
    const links = scan(row.repeat(2048) + '`[unfinished](docs/x.md)\n`` [not-code](docs/y.md)', open);
    return { count: links.length, partial: open.size, offsets: links.every((link: any, i: number) => {
      const start = i * row.length + head.length;
      return link.start === start && link.end === start + real.length && open.has(link.end + 1) && !link.image &&
        link.label === 'x]y' && link.href === 'docs/a(1).md' && link.title === 'escaped "note"';
    }) };
  });
  expect(result).toEqual({ count: 2048, partial: 2048, offsets: true });
  await isolated([]);
});

test('Z45 inline code cannot splice a target or expose a nested action', async ({page, baseURL}) => {
  const { reply, history, isolated, actions } = await setup(page, baseURL!);
  const hidden = [
    '![ignored `](` label](https://images.invalid/image.png)',
    '[bad](notes:`)` [inside](docs/notes.md#L2-L4) https://docs.invalid/a)',
    '![partial](https://images.invalid/x `)` [inside](docs/notes.md#L2-L4)',
    '[partial](docs/notes.md `)` https://docs.invalid/a',
    '未完 ` [inside](docs/notes.md#L2-L4) https://docs.invalid/a',
  ];
  const split = '[Notes]`sample`(docs/notes.md) ht`code`tps://docs.invalid/a';
  await history([{ kind: 'text', id: 'body', text: [...hidden, split, '`one` 和 `two` [Guide](' + url + ')'].join('\n') }]);
  const rows = reply.locator('p');
  await expect(rows).toHaveCount(hidden.length + 2);
  for (const [i, value] of hidden.entries()) await plain(rows.nth(i), value);
  const pieces = rows.nth(hidden.length);
  expect(await pieces.textContent()).toBe(split.replaceAll('`', ''));
  expect(await pieces.locator('code[data-copy]').allTextContents()).toEqual(['sample', 'code']);
  expect(await reply.locator('p a').allTextContents()).toEqual(['Guide']);
  await expect(rows.last().locator('a')).toHaveAttribute('href', url);
  expect(await actions()).toEqual({ files: 0, exact: 0, previews: 0, copies: 0, links: 0 });
  await isolated([]);
});

for (const language of Object.keys(languages)) test(`Z45 inline history layout ${language}`, async ({ page, baseURL }, info) => {
  const { chat, reply, input, history, isolated, actions } = await setup(page, baseURL!, language);
  const long = 'https://docs.invalid/' + 'long-path-'.repeat(14);
  await history([{ kind: 'text', id: 'body', text: [sample, labelled, cjk, `『${long}』`,
    '### ' + 'LongTitle'.repeat(12)].join('\n') }], cjk.split(' **')[0]!);
  await expect(chat.locator('html')).toHaveAttribute('lang', language);
  const lines = reply.locator('p'), target = lines.nth(1), reference = reply.locator('li a[href]');
  const hovered = async (link: Locator) => {
    await link.hover(); await link.focus(); await expect(link).toBeFocused();
    return link.evaluate(el => {
      const s = getComputedStyle(el);
      return [s.fontSize, s.color, s.padding, s.borderWidth, s.textDecorationLine];
    });
  };
  await expect(lines).toHaveCount(4);
  await input.fill('first\nsecond'); await input.evaluate((el: HTMLTextAreaElement) => el.setSelectionRange(1, 7));
  for (const width of [320, 760]) for (const theme of ['light', 'dark'] as const) {
    await page.setViewportSize({ width: width === 320 ? 320 : 1310, height: 1080 });
    await page.emulateMedia({ colorScheme: theme });
    await expect(chat.locator('html')).toHaveAttribute('data-theme', theme);
    await expect.poll(() => chat.locator('[data-chat-view]').evaluate(el => el.clientWidth)).toBe(width);
    const anchor = target.locator('a[href]');
    const adjacent = await hovered(reference);
    expect.soft(await hovered(anchor)).toEqual(adjacent);
    const metrics = await reply.evaluate(el => {
      const doc = el.ownerDocument, rows = el.querySelectorAll('p'), pre = el.querySelector('pre')!;
      const style = getComputedStyle(rows[1]!), code = getComputedStyle(rows[1]!.querySelector('code')!);
      pre.scrollLeft = 32;
      return { scroll: pre.scrollLeft > 0, overflow: Math.max(...[doc.documentElement, doc.querySelector('[data-chat-view]')!,
        el.closest('[data-role=messages]')!, el, ...rows].map(n => n.scrollWidth - n.clientWidth)),
        font: style.fontSize, line: style.lineHeight, margin: style.marginBottom, border: code.borderWidth, padding: code.padding,
        aligned: rows[0]!.getBoundingClientRect().left === rows[1]!.getBoundingClientRect().left };
    });
    const shot = language === 'ja' && (width === 320 ? theme === 'light' : theme === 'dark');
    if (shot) {
      console.log('Z45:' + JSON.stringify({ width, adjacent, ...metrics }));
      await reply.screenshot({ path: info.outputPath(`inline-${width}.png`), animations: 'disabled' });
    }
    expect.soft(metrics.overflow).toBeLessThanOrEqual(1);
    expect.soft(metrics).toMatchObject({ scroll: true, aligned: true });
    expect.soft(await anchor.evaluate(a => a.textContent === 'Guide')).toBe(true);
    expect.soft(await lines.last().locator('a').evaluateAll((nodes, long) => nodes.length === 1 && nodes[0]!.getAttribute('href') === long, long)).toBe(true);
  }
  expect.soft(await chat.locator('[data-role=user] .userMessage_07S1Yg a').count()).toBe(5);
  expect(await input.evaluate((el: HTMLTextAreaElement) => el.value === 'first\nsecond' && el.selectionStart === 1 && el.selectionEnd === 7)).toBe(true);
  expect(await actions()).toEqual({ files: 0, exact: 0, previews: 0, copies: 0, links: 0 });
  await isolated([]);
});

const noActions = { files: 0, exact: 0, previews: 0, copies: 0, links: 0 };
const openers = ['[', '![', '\\![', '\\\\![', '\\\\\\!['];

// Read the scanner and rendered nodes separately. A matching URL alone could be a bare link.
test('Z58 raw offsets and unfinished destinations across message patches', async ({page, baseURL}) => {
  const { chat, reply, actions, isolated } = await setup(page, baseURL!);
  const emit = (message: object) => chat.locator('html').evaluate((el, event) => Reflect.get(el.ownerDocument.defaultView!, 'emitSample')(event), message);
  await emit({type:'message/append', message:{ id:'sample', role:'assistant', pending:true, segments:[] }});
  const prefix = '🌐 · ';
  const steps = ['', 'https://docs.invalid/a', url, url + ') · end'];
  for (const [step, tail] of steps.entries()) {
    const lines = openers.map(opener => `${prefix}${opener}Guide](${tail}`);
    const done = step === steps.length - 1;
    await emit({type:'message/patch', id:'sample', pending:!done, segments:[{id:'body',kind:'text',text:lines.join('\n')}]});
    const ps = reply.locator('p'); await expect(ps).toHaveCount(lines.length);
    const stats = await ps.evaluateAll((nodes, {lines, prefix, url}) => nodes.map((p, i) => {
      const unfinished = new Set<number>(), line = lines[i]!;
      const scan = Reflect.get(p.ownerDocument.defaultView!, 'llsScanMarkdownLinks');
      const links = scan(line, unfinished), link = links[0], a = p.querySelector('a');
      return { start: link?.start ?? [...unfinished][0], unfinished: unfinished.size, scanned: links.length,
        end: link?.end, image: link?.image, label: link?.label === 'Guide', target: link?.href === url,
        controls: p.querySelectorAll('a, img, [role=link], button').length, named:a?.textContent === 'Guide',
        exact: a?.getAttribute('href') === url, literal:p.textContent === line,
        prose: p.textContent === prefix + line.slice(prefix.length, line.indexOf('[')) + 'Guide · end' };
    }), {lines, prefix, url});
    console.log('Z58:' + JSON.stringify({step, stats}));
    for (const [i, opener] of openers.entries()) {
      const image = i === 1 || i === 3, named = done && !image;
      const start = prefix.length + opener.length - 1 - Number(image);
      expect.soft(stats[i], `opener=${i} patch=${step}`).toEqual({start, unfinished: Number(!done), scanned:Number(done),
        end: done ? lines[i]!.length - ' · end'.length : undefined, image:done ? image : undefined, label:done, target:done,
        controls:Number(named), named, exact:named, literal:!named, prose:named});
    }
    expect(await actions()).toEqual(noActions);
  }
  await isolated([]);
});

test('Z58 live deltas, final and history preserve the label, copy and keyboard target', async ({page, baseURL}) => {
  const {submit, push, stop, reply, remount, actions, copied, isolated} = await setup(page, baseURL!);
  await submit();
  const head = 'Before \\![Guide](', mid = url.indexOf('_(b)');
  let current = '';
  for (const delta of [head, url.slice(0, mid), url.slice(mid)]) {
    current += delta;
    await push({type:'text', segment:0, delta});
    const p = reply.locator('p'); await expect(p).toContainText(current);
    await plain(p, current);
    expect(await actions()).toEqual(noActions);
  }
  await push({type:'text', segment:0, delta:') after\n\\![Notes](docs/notes.md#L2-L4)'});
  const first = reply.locator('p').first(), web = first.locator('a');
  const visible = 'Before \\!Guide after';
  for (const phase of ['live', 'final', 'history']) {
    if (phase === 'final') {
      await push({type:'usage',input:1,output:2,cached:0,cacheWrite:null});
      await push({type:'terminal',outcome:'succeeded'}); await expect(stop).toHaveCount(0);
    }
    if (phase === 'history') await remount();
    await expect(reply.locator('p')).toHaveCount(2);
    const found = await reply.locator('p a').evaluateAll((nodes, url) => ({
      count:nodes.length, web:nodes[0]?.textContent === 'Guide' && nodes[0].getAttribute('href') === url &&
        nodes[0].getAttribute('rel') === 'noopener noreferrer' && nodes[0].getAttribute('target') === '_blank',
      file:nodes[1]?.textContent === 'Notes' && nodes[1].getAttribute('role') === 'link' && !nodes[1].hasAttribute('href')
    }), url);
    expect.soft(found, phase).toEqual({count:2, web:true, file:true});
    expect.soft(await first.evaluate((el, v) => el.textContent === v, visible)).toBe(true);
    if (!found.web || !found.file) continue;
    await web.hover(); await web.focus(); await expect(web).toBeFocused(); await web.press('Enter');
    await reply.locator('p a[role=link]').press('Enter');
    const n = phase === 'final' ? 2 : 1;
    expect(await actions()).toEqual({...noActions, links:n, files:n, exact:n});
    if (phase === 'history') {
      expect(await first.evaluate((el, value) => {
        const sel = el.ownerDocument.getSelection()!; sel.selectAllChildren(el);
        el.dispatchEvent(new Event('copy', {bubbles:true, cancelable:true}));
        return sel.toString() === value;
      }, visible)).toBe(true);
      await copied(visible);
      expect(await actions()).toEqual({...noActions, links:1, files:1, exact:1, copies:1});
    }
  }
  await isolated(['submit_execution','watch_execution']);
});

test('Z58 one-shot and expanded tool keep rejected targets and code atomic', async ({page, baseURL}) => {
  const {chat, reply, submit, push, actions, isolated} = await setup(page, baseURL!);
  const escaped = `\\![Guide](${url} "Note ) end")`;
  const protectedLines = [`![Guide](${url})`, `\\\\![Guide](${url})`, `\\![bad](ftp://www.docs.invalid/x)`,
    `\\![bad](../docs/file.md)`, `\\![outer](notes:bad [nested](${url}) [file](docs/notes.md#L2-L4))`,
    `\\![bad](data:text/plain,blocked "see ${url}")`, `\\![open](${url} "partial ) ${url}`,
    `\\![open](${url} [nested](docs/notes.md#L2-L4)`, `![partial](${url}`];
  const text = [...protectedLines, escaped, '`' + escaped + '`', `- \\![open](${url}\n  [Next](${url})`].join('\n');
  const check = async (root: Locator, phase: string) => {
    await expect(root.locator('p')).toHaveCount(protectedLines.length + 2);
    const state = await root.evaluate((el, {protectedLines, escaped, url}) => {
      const ps = Array.from(el.querySelectorAll('p')), a = Array.from(el.querySelectorAll('a'));
      return { protected: protectedLines.every((s,i) => ps[i]!.textContent === s && !ps[i]!.querySelector('a, img, button, [role=link], [data-copy]')),
        controls:el.querySelectorAll('a, img, button, [role=link]').length,
        closed:a[0]?.textContent === 'Guide' && a[0].getAttribute('href') === url && a[0].title === 'Note ) end',
        code:ps.at(-1)?.querySelector('code[data-copy]')?.textContent === escaped && !ps.at(-1)?.querySelector('a'),
        next:a[1]?.textContent === 'Next' && a[1].closest('li') !== null && a[1].getAttribute('href') === url };
    }, {protectedLines, escaped, url});
    expect.soft(state, phase).toEqual({protected:true, controls:2, closed:true, code:true, next:true});
    for (const i of [0, 2, 4, 6]) await root.locator('p').nth(i).click();
    expect(await actions()).toEqual(noActions);
  };
  await chat.locator('html').evaluate((el, text) => Reflect.get(el.ownerDocument.defaultView!, 'emitSample')({
    type:'message/append',message:{id:'sample',role:'assistant',segments:[{kind:'text',id:'body',text}]},
  }), text);
  await check(reply.locator('[data-segment-id=body]'), 'one-shot');
  await submit();
  await push({type:'tool',id:'read',segment:0,name:'Read',input:{file_path:'sample'}});
  await push({type:'toolResult',id:'read',segment:0,failed:false,content:text});
  const toggle = reply.locator('.toolSummary_ZUQaOA');
  await toggle.hover(); await toggle.press('Space'); await expect(toggle).toHaveAttribute('aria-expanded','true');
  await check(reply.locator('.toolResultMarkdown_ZUQaOA'), 'expanded');
  await toggle.press('Enter'); await expect(toggle).toHaveAttribute('aria-expanded','false');
  await isolated(['submit_execution','watch_execution']);
});

for (const language of Object.keys(languages)) test(`Z58 desktop inline layout ${language}`, async ({page, baseURL}, info) => {
  const {chat, history, actions, isolated} = await setup(page, baseURL!, language);
  await history(linkSample);
  await linkLayout(chat, language, info, async (width, theme) => {
    await page.setViewportSize({width:width === 320 ? 320 : 1310, height:1080});
    await page.emulateMedia({colorScheme:theme});
  });
  expect(await actions()).toEqual(noActions);
  await isolated([]);
});

test('Z68 scanner distinguishes plain ticks and protects original target offsets',async({page,baseURL})=>{
  const {chat,isolated}=await setup(page,baseURL!);
  await scanReport(chat);await isolated([]);
});

test('Z68 plain user raw text, paired spans and reserved targets on history return',async({page,baseURL})=>{
  const {chat,history,actions,isolated,remount}=await setup(page,baseURL!);
  const rows=[...userRows,...literalRows,...punctuationRows];
  const targets=[...expectedUser,...literalRows.map(()=>[]),...expectedMarks];
  const raw=rows.join('\n');
  const emit=(value:string)=>chat.locator('html').evaluate((el,text)=>Reflect.get(el.ownerDocument.defaultView!,'emitSample')({
    type:'message/append',message:{id:'raw',role:'user',text,segments:[]}}),value);
  await emit(raw);
  const user=chat.locator('[data-role=user] .userMessage_07S1Yg');
  await userReport(user,rows,targets,'raw');
  await history([{kind:'text',id:'body',text:'example'}],raw);
  for(const phase of ['history','returned']){
    if(phase==='returned')await remount();
    await userReport(user,rows,targets,phase);
    expect(await actions()).toEqual(noActions);
  }
  await isolated([]);
});

test('Z68 unpaired and escaped ticks before atomic targets at every cut',async({page,baseURL})=>{
  const {chat,actions,isolated}=await setup(page,baseURL!);
  const user=chat.locator('[data-role=user] .userMessage_07S1Yg');
  const starts=['[','![','\\![','\\\\![','\\\\\\!['];
  for(const [i,end]of ['',address.slice(0,21),address,address+') after '+address].entries()){
    const rows=['`','\\`','`code` `'].flatMap(tick=>starts.map(s=>'prefix '+tick+' '+s+'Guide]('+end));
    await chat.locator('html').evaluate((el,{rows,i})=>Reflect.get(el.ownerDocument.defaultView!,'emitSample')({
      type:'message/append',message:{id:'cut-'+i,role:'user',text:rows.join('\n'),segments:[]}}),{rows,i});
    await userReport(user.nth(i),rows,rows.map(()=>i===3?[address]:[]),'cut-'+i);
  }
  await chat.locator('html').evaluate((el,rows)=>Reflect.get(el.ownerDocument.defaultView!,'emitSample')({
    type:'message/append',message:{id:'blocked',role:'user',text:rows.join('\n'),segments:[]}}),literalRows);
  const rejected=user.last();await userReport(rejected,literalRows,literalRows.map(()=>[]),'blocked');
  await rejected.click();expect(await actions()).toEqual(noActions);await isolated([]);
});

test('Z68 Markdown compatibility, split, terminal, history and expanded tool',async({page,baseURL})=>{
  const {reply,submit,push,stop,remount,actions,isolated,copied}=await setup(page,baseURL!);
  await submit();const lines=[...markdownCases,...punctuationRows];
  const first=lines.slice(0,7).join('\n')+'\npair `sample https://inside.invalid/hidden';
  await push({type:'text',segment:0,delta:first});
  await expect(reply.locator('p')).toHaveCount(8);await expect(reply.locator('p a, p code')).toHaveCount(0);
  const all=lines.join('\n');expect(all.startsWith(first)).toBe(true);
  await push({type:'text',segment:0,delta:all.slice(first.length)});
  const content=reply.locator('.markdownRoot_07S1Yg').first();
  await markdownReport(content,'stream');
  await push({type:'tool',id:'read',segment:1,name:'Read',input:{file_path:'sample'}});
  await push({type:'toolResult',id:'read',segment:1,failed:false,content:all});
  const toggle=reply.locator('.toolSummary_ZUQaOA');await toggle.hover();await toggle.press('Space');
  const result=reply.locator('.toolResultMarkdown_ZUQaOA');await expect(result).toBeVisible();
  await markdownReport(result,'tool');expect(await actions()).toEqual(noActions);
  const toolLinks=result.locator('p').nth(7).locator('a');
  await toolLinks.first().press('Enter');await toolLinks.last().press('Enter');
  expect(await actions()).toEqual({...noActions,links:1,files:1,exact:1});
  await toggle.press('Enter');await expect(toggle).toHaveAttribute('aria-expanded','false');
  await push({type:'usage',input:1,output:2,cached:0,cacheWrite:null});
  await push({type:'terminal',outcome:'succeeded'});await expect(stop).toHaveCount(0);
  await markdownReport(content,'terminal');await remount();await markdownReport(content,'history-markdown');
  expect(await actions()).toEqual(noActions);
  const pair=content.locator('p').nth(7);await pair.locator('code[data-copy]').click();await copied('sample https://inside.invalid/hidden');
  await pair.locator('a').first().press('Enter');await pair.locator('a').last().press('Enter');
  expect(await actions()).toEqual({...noActions,links:1,files:1,exact:1,copies:1});
  await isolated(['submit_execution','watch_execution']);
});

test('message copy: user originals, private attachment labels and language switches stay isolated',async({page,baseURL})=>{
  const {chat,input,history,copied,actions,isolated}=await setup(page,baseURL!);
  const original='  first  `literal`\n\n**next** '+address+'  \n';
  await history([{kind:'text',id:'body',text:'sample'}],original);
  await input.fill('draft');
  const button=chat.locator('[data-id=sample-user] .user-message-copy');
  await button.press('Enter');await copied(original);
  await chat.locator('html').evaluate(el=>{
    const send=Reflect.get(el.ownerDocument.defaultView!,'emitSample');
    send({type:'message/append',message:{id:'private',role:'user',privateAttachmentPrompt:true,text:'not displayed',segments:[
      {kind:'text',id:'first',text:'public line'}, {kind:'text',id:'second',sourceText:'second line'}]}});
    send({type:'message/append',message:{id:'blank',role:'user',text:'  ',segments:[]}});
    send({type:'message/append',message:{id:'invalid-time',role:'user',createdAt:9e15,text:'legacy',segments:[]}});
    send({type:'message/append',message:{id:'image-result-fixture',role:'user',segments:[{kind:'text',text:'status'}]}});
    send({type:'i18n/update',language:'de'});
  });
  await expect(button).toHaveAccessibleName('Kopieren');
  await expect(chat.locator('[data-id=blank] .user-message-copy,[data-id=image-result-fixture] .user-message-copy')).toHaveCount(0);
  await expect(chat.locator('[data-id=private] time,[data-id=invalid-time] time')).toHaveCount(0);
  const label=chat.locator('[data-id=private] .user-message-copy');
  await expect(label).toHaveAccessibleName('Kopieren');await label.hover();await label.click();
  await copied('public line\nsecond line');await expect(input).toHaveValue('draft');
  expect(await actions()).toEqual({...noActions,copies:2});await isolated([]);
});

test('Z68 selected text and bare target after a literal tick survive copy and language change',async({page,baseURL})=>{
  const {chat,history,copied,actions,input,isolated}=await setup(page,baseURL!);
  const text='literal ` **plain** '+address+' end';
  await history([{id:'body',kind:'text',text:'sample'}],text);
  await input.fill('draft\nsecond line');
  const user=chat.locator('[data-role=user] .userMessage_07S1Yg');
  expect(await user.evaluate((el,s)=>{
    const selection=el.ownerDocument.getSelection()!;selection.selectAllChildren(el);
    el.dispatchEvent(new Event('copy',{bubbles:true,cancelable:true}));
    const same=selection.toString()===s;selection.removeAllRanges();return same;
  },text)).toBe(true);await copied(text);
  await chat.locator('html').evaluate(el=>Reflect.get(el.ownerDocument.defaultView!,'emitSample')({type:'i18n/update',language:'ja'}));
  await expect(chat.locator('html')).toHaveAttribute('lang','ja');await expect(input).toHaveValue('draft\nsecond line');
  const facts=await userReport(user,[text],[[address]],'copy');
  if(!facts.bad.length){
    await user.locator('a').hover();await user.locator('a').press('Enter');
    expect(await actions()).toEqual({...noActions,copies:1,links:1});
  }
  await isolated([]);
});

test('Z68 empty pairs, double runs and escapes keep their literal boundaries',async({page,baseURL})=>{
  const {chat,history,reply,isolated,actions}=await setup(page,baseURL!);
  const inner='https://inside.invalid/hidden';
  const rows=['empty `` '+address,'double ``example '+inner+'`` '+address,
    'open ``example '+inner,'escaped \\`code '+inner+'` '+address,
    'ticks `sample` ` [hidden]('+inner+') '+address,
    'escape \\` [hidden]('+inner+') '+address];
  await history([{id:'body',kind:'text',text:rows.join('\n')}],rows.join('\n'));
  const user=chat.locator('[data-role=user] .userMessage_07S1Yg');
  await userReport(user,rows,[[],[],[],[address],[address],[address]],'ambiguous-plain');
  const facts=await reply.locator('p').evaluateAll((ps,{rows,address})=>({
    count:ps.map(p=>p.querySelectorAll('a').length),codes:ps.map(p=>p.querySelectorAll('code[data-copy]').length),
    literal:ps.every((p,i)=>p.textContent===(i===3||i===4?rows[i]!.replace(/`([^`]+)`/,'$1'):rows[i])),
    exact:ps[3]?.querySelector('a')?.getAttribute('href')===address,
  }),{rows,address});
  console.log('Z68:'+JSON.stringify({phase:'ambiguous-markdown',...facts}));
  expect(facts).toEqual({count:[0,0,0,1,0,0],codes:[0,0,0,1,1,0],literal:true,exact:true});
  expect(await actions()).toEqual(noActions);await isolated([]);
});

test('Z68 overlapping tick and target boundaries do not expose a nested action',async({page,baseURL})=>{
  const {chat,history,actions,isolated}=await setup(page,baseURL!);
  const inner='https://inside.invalid/hidden';
  const blocked=['[x](','![x](','\\![x]('].flatMap(prefix=>[
    'lone ` '+prefix+'notes:bad `)` '+inner+')',
    'lone ` '+prefix+'notes:bad `x】'+inner+')',
    'lone ` '+prefix+'notes:bad ` '+inner,
    'lone ` '+prefix+'notes:bad `code` x】'+inner+')',
    'lone ` '+prefix+inner+' "escaped `) x】'+inner+'")',
    'lone ` '+prefix+'notes:bad ` '+inner+' [nested](docs/notes.md#L2-L4))',
    'lone ` '+prefix+'notes:bad ` [nested]('+inner+') '+inner,
    'lone ` [label ` x】'+inner+'](notes:bad)',
    '(lone ` '+prefix+'notes:bad ` x】'+inner+')',
    '[lone ` '+prefix+'notes:bad ` x】'+inner+')',
    'lone ` '+prefix+'notes:bad (`)` '+inner+') '+inner+')',
    'lone ` '+prefix+'notes:bad ` X】'+inner,
    'lone ` '+prefix+'notes:bad` X】'+inner,
    'lone ` '+prefix+'bad "title`) X】'+inner,
    '`[sample](x "bad` '+prefix+'notes:bad '+inner+')',
    'lone ` '+prefix+'notes:bad `mark` '+inner+')',
    'literal `word '+prefix+'notes:bad`mark` X】'+inner+')',
    'literal `word '+prefix+'bad "caption`) x】'+inner+'")',
    'literal `word '+prefix+'notes:bad` X】'+inner+')',
    'literal `word '+prefix+'notes:bad` X】'+inner,
    'literal `word '+prefix+'notes:bad` '+inner+')',
    'literal `word '+prefix+'bad "caption` '+inner+'")',
    'literal `word '+prefix+'bad "caption` '+inner,
    'literal `word '+prefix+'../invalid.md` '+inner+')',
    'literal `word '+prefix+'../invalid.md "caption` '+inner+'")',
    'literal `word '+prefix+'docs/a.md "caption` '+inner+'")',
    'literal `word '+prefix+'docs/a.md` '+inner+')',
    'literal `word '+prefix+'../invalid.md` '+inner,
    'literal `word '+prefix+'../invalid.md "caption` '+inner,
  ]);
  const outside=['`[example](docs/a.md)` '+address,'`[incomplete](docs/a.md` '+address,
    '`sample [incomplete](docs/a.md` '+address,
    '`[example](docs/a.md "open` '+address,
    '`[brackets](docs/guide.md)` '+address,
    'lone ` [x](notes:bad `code` x】'+inner+') '+address,
    'lone ` ![x](notes:bad `x】'+inner+') '+address,
    'literal ` [x](notes:bad) '+address];
  const rows=[...blocked,...outside];
  await history([{id:'body',kind:'text',text:'example'}],rows.join('\n'));
  const user=chat.locator('[data-role=user] .userMessage_07S1Yg');
  await userReport(user,rows,[...blocked.map(()=>[]),...outside.map(()=>[address])],'overlaps');
  const extras=await user.evaluate(el=>Array.from(el.querySelectorAll('a')).filter(a=>a.hostname==='inside.invalid').length);
  expect(extras).toBe(0);expect(await actions()).toEqual(noActions);await isolated([]);
});

test('Z68 long line scan and plain rendering stay bounded',async({page,baseURL})=>{
  const {chat,actions,isolated}=await setup(page,baseURL!);
  await longLine(chat);expect(await actions()).toEqual(noActions);await isolated([]);
});

for(const language of Object.keys(languages))test(`Z68 desktop tick layout ${language}`,async({page,baseURL},info)=>{
  layoutStage(info,'setup');
  const {chat,history,actions,isolated}=await setup(page,baseURL!,language);
  layoutStage(info,'history');
  await history(layoutSegments,layoutUser);
  await tickLayout(chat,language,info,async(width,theme)=>{
    await page.setViewportSize({width:width===320?320:1310,height:1080});await page.emulateMedia({colorScheme:theme});
  });
  layoutStage(info,'actions');expect(await actions()).toEqual(noActions);
  layoutStage(info,'isolation');await isolated([]);
});

test('Z70 long line keeps example targets local with repeated title-like text',async({page,baseURL})=>{
  const {chat,actions,isolated}=await setup(page,baseURL!);
  await longLine(chat,true);expect(await actions()).toEqual(noActions);await isolated([]);
});

test('S-2 desktop file continuations cannot end inside another literal',async({page,baseURL})=>{
  const {chat,history,actions,isolated}=await setup(page,baseURL!);
  await history([{id:'body',kind:'text',text:'sample'}],boundaryText);
  await page.setViewportSize({width:320,height:1080});
  await expect.poll(()=>chat.locator('[data-chat-view]').evaluate(el=>el.clientWidth)).toBe(320);
  await checkLiteralBoundaries(chat.locator('[data-role=user] .userMessage_07S1Yg'),'desktop');
  expect(await actions()).toEqual({...noActions,links:1});await isolated([]);
});

test('Z70 desktop file examples consume a single closing tick at the original offsets',async({page,baseURL})=>{
  const {chat,isolated}=await setup(page,baseURL!);
  await exampleOffsets(chat);await isolated([]);
});

test('Z70 desktop plain file examples, titles and quotes on append and remount',async({page,baseURL})=>{
  const {chat,history,actions,isolated,remount}=await setup(page,baseURL!);
  const text=exampleRows.join('\n');
  await chat.locator('html').evaluate((el,text)=>Reflect.get(el.ownerDocument.defaultView!,'emitSample')({
    type:'message/append',message:{id:'raw',role:'user',text,segments:[]}}),text);
  const user=chat.locator('[data-role=user] .userMessage_07S1Yg');
  await checkExamples(user,'desktop-raw');
  await history([{id:'body',kind:'text',text:'sample'}],text);
  await checkExamples(user,'desktop-history');
  await remount();await checkExamples(user,'desktop-return');
  expect(await actions()).toEqual(noActions);await isolated([]);
});

test('Z70 desktop literal selection survives language replay and opens only the outer URL',async({page,baseURL})=>{
  const {chat,history,copied,actions,isolated}=await setup(page,baseURL!);
  await history([{id:'body',kind:'text',text:'sample'}],copyExample);
  const user=chat.locator('[data-role=user] .userMessage_07S1Yg');
  await selectExample(user);await copied(copyExample);
  await chat.locator('html').evaluate(el=>Reflect.get(el.ownerDocument.defaultView!,'emitSample')({type:'i18n/update',language:'de'}));
  await expect(chat.locator('html')).toHaveAttribute('lang','de');
  const facts=await userReport(user,[copyExample],[[address]],'desktop-selection');
  if (!facts.bad.length) {
    await user.locator('a').hover();await user.locator('a').press('Enter');
    expect(await actions()).toEqual({...noActions,copies:1,links:1});
  }
  await isolated([]);
});

test('Z70 desktop right single quote in live text, tool and completed history',async({page,baseURL})=>{
  const {submit,push,reply,actions,isolated,remount,stop}=await setup(page,baseURL!);
  await submit();await push({type:'text',segment:0,delta:partial});
  const body=reply.locator('.markdownRoot_07S1Yg').first();
  await checkProse(body,false);
  await push({type:'text',segment:0,delta:complete.slice(partial.length)});
  await push({type:'tool',id:'read',name:'Read',segment:1,input:{file_path:'sample'}});
  await push({type:'toolResult',id:'read',segment:1,failed:false,content:complete});
  const toggle=reply.locator('.toolSummary_ZUQaOA');await toggle.hover();await toggle.press('Space');
  const result=reply.locator('.toolResultMarkdown_ZUQaOA');await checkProse(result,true);
  expect(await actions()).toEqual(noActions);
  if (await result.locator('a[href]').count()===1) {
    await result.locator('a[href]').press('Enter');await result.locator('[role=link]').press('Enter');
    expect(await actions()).toEqual({...noActions,files:1,exact:1,links:1});
  }
  await toggle.press('Enter');await expect(toggle).toBeFocused();
  await push({type:'usage',input:1,output:2,cached:0,cacheWrite:null});
  await push({type:'terminal',outcome:'succeeded'});await expect(stop).toHaveCount(0);
  await checkProse(body,true);await remount();await checkProse(body,true);
  expect(await actions()).toEqual(noActions);await isolated(['submit_execution','watch_execution']);
});

for(const language of Object.keys(languages))test(`Z70 desktop examples layout ${language}`,async({page,baseURL},info)=>{
  layoutStage(info,'setup');
  const {chat,history,actions,isolated}=await setup(page,baseURL!,language);
  layoutStage(info,'history');
  await history(exampleSegments,exampleUser);
  await tickLayout(chat,language,info,async(width,theme)=>{
    await page.setViewportSize({width:width===320?320:1310,height:1080});await page.emulateMedia({colorScheme:theme});
  },true);
  layoutStage(info,'draft',320,'dark');
  await page.setViewportSize({width:320,height:1080});
  await expect.poll(()=>chat.locator('[data-chat-view]').evaluate(el=>el.clientWidth)).toBe(320);
  await checkExampleDraft(chat,message=>chat.locator('html').evaluate((el,m)=>Reflect.get(el.ownerDocument.defaultView!,'emitSample')(m),message));
  layoutStage(info,'actions');expect(await actions()).toEqual(noActions);
  layoutStage(info,'isolation');await isolated([]);
});
