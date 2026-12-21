import {expect, type FrameLocator, type Locator} from '@playwright/test';
import {address, long, userReport} from './tickLinks';

const file = '`[a](docs/a.md`';
const sample = '`示例 https://inside.invalid/code`';
const rejected = '[x](notes:bad https://inside.invalid/body)';
const image = '![img](https://inside.invalid/pic)';
const after = 'www.example.invalid/next';
const quote = '‘注释’';
export const copyExample = `${file} ${sample} ${address}`;
const pairs = [
  `${file} \`示例\` ${address}`, copyExample,
  ...[2, 3, 8].map(n => `${file} ${(sample + ' ').repeat(n)}${address}`),
  `${file} ${file} ${sample} ${address}`,
  `🌐 \`example [a](docs/a.md\` ${sample} ${address}`,
  `\`[a](docs/a.md "open\` ${sample} ${address}`,
  `\`[a](docs/a.md 'open\` ${sample} ${address}`,
  `\`[a](docs/a.md)\` ${sample} ${address}`,
];
const titles = [file, '`[a](docs/a.md "open`', "`[a](docs/a.md 'open`"].flatMap(start =>
  ['"', "'"].flatMap(q => [image, rejected, '\\'+image].map(target =>
    `${start} text ${q}quote ${target} ${address}`)));
const crossing = [
  'lone ` [x](notes:bad `)` https://inside.invalid/continued)',
  'lone ` [x](notes:bad (`)` https://inside.invalid/part) https://inside.invalid/outer)',
  'literal `word [a](docs/a.md` https://inside.invalid/continued)',
  'literal `word [a](docs/a.md "caption` https://inside.invalid/title")',
  'literal `word [a](docs/a.md "caption` ) https://inside.invalid/title")',
  'lone ` [x](notes:bad `a ) b` https://inside.invalid/continued)',
  'lone ` [x](notes:bad ` ) ` https://inside.invalid/continued)',
  'lone ` [x](notes:bad ` a ) b ` https://inside.invalid/continued)',
  ...[')', ' ) ', 'a ) b'].flatMap(body => [1,2].map(n =>
    'lone ` [x](notes:bad `'+body+'` https://inside.invalid/one '+'`tail` '.repeat(n)+'https://inside.invalid/two)')),
  `lone \` [x](notes:bad \`)\` https://inside.invalid/title) ${sample}`,
  `${file} "title ) https://inside.invalid/title")`,
  `${file} 'title ) https://inside.invalid/title')`,
  `${file} ${file} https://inside.invalid/one) https://inside.invalid/two)`,
  `${file} (nested (parentheses)) https://inside.invalid/continued)`,
  `\`[x](notes:bad\` text) ${sample}`,
  `lone \` [x](notes:bad \`foo) ${sample}`,
  `lone \` [x](notes:bad \`) ${sample}`,
  `lone \` [x](notes:bad \`foo) ${sample} ${sample}`,
  `\`[x](notes:bad\`text)${sample}`,
  'lone ` [x](notes:bad `foot ) ` https://inside.invalid/continued)',
  'lone ` [x](notes:bad `)`see https://inside.invalid/one `next` https://inside.invalid/two)',
  'lone ` [x](notes:bad `)`hello https://inside.invalid/one world` https://inside.invalid/two)',
  'lone ` [x](notes:bad `)`hello https://inside.invalid/one world` https://inside.invalid/two) `tail`',
  'lone ` [x](notes:bad `title ) word`after https://inside.invalid/one `word` https://inside.invalid/two)',
  '`[a](docs/a.md "open` [caption] https://inside.invalid/title")',
  `${file} "[caption] ) https://inside.invalid/title")`,
  '`[a](docs/a.md "open` [(] ) https://inside.invalid/title")',
  `${file} text "quote ![img](https://inside.invalid/pic ") https://inside.invalid/caption")`,
  `${file} text 'quote ![img](https://inside.invalid/pic ') https://inside.invalid/caption')`,
  `${file} text) ${sample}`,
  `${file} ${sample} (suffix)`,
  `([outer ${file} label](notes:bad https://inside.invalid/label))`,
  `lone \` [label \` https://inside.invalid/name](notes:bad)`,
].map(text => `${text} ${address}`);
const protectedRows = [
  `\`[a](../a.md\` ${address}`,
  `\`[a](notes:bad\` ${sample} ${address}`,
  `${file} text "quote ![img](${address}`,
  `${file} text 'quote [x](notes:bad ${address}`,
  `${file} text "quote ${image} ${rejected}`,
  `${file} ${sample} [open](notes:bad ${address}`,
  `${file} ${sample} ${image} [open](notes:bad ${address}`,
  `${file} text "quote [x](notes:bad ${address} "caption")`,
  `${file} ${file} text 'quote ${rejected}`,
  `\`[a](docs/a.md "open\` ${image} text "quote ${rejected}`,
  `\`[a](docs/a.md "open\` ${image} text "quote ${rejected} more`,
  `${quote}ftp://www.example.invalid/ ${quote}//www.example.invalid/ ${quote}src/www.example.invalid/`,
  `![img](${quote}${address}) [bad](notes:bad ${quote}${after})`,
  `\`sample ${quote}${address}\``,
];
const marks = ['', ' '].map(gap => `${quote}${gap}${address}。${quote}${gap}${after}。`);
export const exampleRows = [...pairs, ...titles, ...crossing, ...protectedRows, ...marks];
export async function checkExamples(root: Locator, phase: string) {
  const targets = [...[...pairs, ...titles, ...crossing].map(() => [address]),
    ...protectedRows.map(() => []), ...marks.map(() => [address, after])];
  const report = await userReport(root, exampleRows, targets, phase);
  const inside = await root.locator('a[href*="inside.invalid"]').count();
  console.log('Z70:'+JSON.stringify({phase, inside, wrong: report.bad, anchors: report.anchors}));
  expect.soft(inside).toBe(0);
}

const outside = 'https://outside.invalid/end';
const middle = 'https://middle.invalid/m';
const boundaries = [
  `${file} \`[) https://inside.invalid/one\``,
  '`[a](docs/a.md "open` `") https://inside.invalid/two`',
  `${file} prose ${middle} more )`, // Ambiguous: observe the middle URL, don't prescribe a distance cutoff.
  `${file} "open \`") https://inside.invalid/three\``,
  'literal `[a](docs/a.md "open` `foo` `") https://inside.invalid/seven`',
  'literal `[a](docs/a.md "open` `foo` https://inside.invalid/title")',
  `${file} "open \`foo\` https://inside.invalid/continued")`,
].map(row => `${row} ${outside}`);
export const boundaryText = boundaries.join('\n');

export async function checkLiteralBoundaries(root: Locator, phase: string) {
  const counts = await root.evaluate(el => {
    const lines = [{inside:0, outside:0, middle:0}];
    for (const node of el.childNodes) {
      if (node.nodeName === 'BR') lines.push({inside:0, outside:0, middle:0});
      if (node.nodeName !== 'A') continue;
      const host = (node as HTMLAnchorElement).hostname, line = lines.at(-1)!;
      if (host === 'inside.invalid') line.inside++;
      if (host === 'outside.invalid') line.outside++;
      if (host === 'middle.invalid') line.middle++;
    }
    return lines;
  });
  const targets = boundaries.map((_, i) => i === 2 && counts[i]?.middle ? [middle, outside] : [outside]);
  const report = await userReport(root, boundaries, targets, phase);
  const metrics = await root.evaluate(el => {
    const doc = el.ownerDocument;
    return Math.max(...[doc.documentElement, doc.querySelector('[data-chat-view]')!, el].map(n => n.scrollWidth - n.clientWidth));
  });
  console.log('S2:'+JSON.stringify({phase, counts, overflow:metrics, ...report}));
  expect(metrics).toBeLessThanOrEqual(1);
  const links = root.locator(`a[href="${outside}"]`);
  await links.last().focus();
  await links.last().hover();
  await expect(links.last()).toBeFocused();
  await expect(links.last()).toHaveCSS('text-decoration-line','underline');
  await links.last().press('Enter');
}

// Check the public scanner's original offsets separately from the renderer. In
// this fixture only the one known relative path qualifies for the exception.
export async function exampleOffsets(frame: FrameLocator) {
  const facts = await frame.locator('html').evaluate((el, {file, sample, image, rejected}) => {
    const scan = Reflect.get(el.ownerDocument.defaultView!, 'llsScanMarkdownLinks');
    const isFile = (path: string) => path === 'docs/a.md';
    const prefix = '🌐 ' + file + ' ' + sample + ' ';
    const spans = new Map<number,number>(), unfinished = new Set<number>();
    const tail = '![open](docs/';
    const text = prefix + image + ' ' + tail;
    const links = scan(text, unfinished, spans, false, isFile);
    const wrong: number[] = [];
    for (const [n,start] of [file, '`[a](docs/a.md "open`', "`[a](docs/a.md 'open`"].entries()) {
      for (const q of ["'", '"']) {
        const before = start + ' text ' + q + 'quote ';
        const tokens = scan(before+rejected, new Set(), new Map(), false, isFile);
        if (tokens.length !== 1 || tokens[0].start !== before.length || tokens[0].end !== before.length+rejected.length) wrong.push(n);
      }
    }
    const crossing = 'lone ` [x](notes:bad `)` more)';
    const ranges = new Map();
    scan(crossing+' end', new Set(), ranges, false, isFile);
    const other = new Set();
    scan(file+' outside', other, new Map(), false, () => false);
    return {spans: [...spans], unfinished: [...unfinished], wrong, links: links.map((l:any) => [l.start,l.end,l.image]),
      whole: ranges.get(5) === crossing.length, closingReopened:ranges.has(crossing.indexOf('`)')), rejectedFile:other.has(0)};
  }, {file,sample,image,rejected});
  const second = 3+file.length+1, start = second+sample.length+1;
  console.log('Z70:'+JSON.stringify({phase:'offsets', ...facts}));
  expect(facts).toEqual({spans:[[3,3+file.length],[second,second+sample.length]], unfinished:[start+image.length+1],
    wrong:[],links:[[start,start+image.length,true]],whole:true,closingReopened:false,rejectedFile:true});
}

export async function selectExample(root: Locator) {
  expect(await root.evaluate((el, text) => {
    const selection = el.ownerDocument.getSelection()!;
    selection.selectAllChildren(el);
    const matched = selection.toString() === text;
    const handled = !el.dispatchEvent(new Event('copy', {bubbles:true, cancelable:true}));
    selection.removeAllRanges();
    return matched && handled;
  }, copyExample)).toBe(true);
}

export const exampleUser = [`A · ${address}`, `B · ${copyExample}`, `C · ${image}`, `D${quote}${long}`].join('\n');
const prose = [`A · [Guide](${long})`, `B · ${sample} [Guide](${long})`, `C · ${image}`, `D${quote}${long}`].join('\n');
export const exampleSegments = [
  {id:'body',kind:'text',text:prose+'\n\n```ts\n'+'long_code '.repeat(52)+'\n```'},
  {id:'tool',kind:'tool',tool:{name:'Read',status:'success',input:{file_path:'sample'},resultText:prose}},
];
export async function checkExampleDraft(frame: FrameLocator, receive: (message: object) => Promise<unknown>) {
  const input = frame.locator('[data-role=composer]'), send = frame.locator('[data-role=send]');
  const name = 'example-notes-'.repeat(7)+'file.md';
  await receive({type:'composer/addAttachments',attachments:[{name,path:name}]});
  const chip = frame.locator('[data-role=attachments] .attachment-pill');
  await expect(chip).toHaveAttribute('title',name);
  await receive({type:'compaction/started'});
  await expect(input).toBeDisabled();await expect(send).toBeDisabled();
  await expect(frame.locator('[data-role=attach-file]')).toBeDisabled();
  await receive({type:'compaction/finished'});
  await expect(input).toBeEnabled();await expect(input).toHaveValue('draft\nsecond line');
  await expect(chip).toHaveAttribute('title',name);
  const overflow = await chip.evaluate(el => {
    const doc=el.ownerDocument;
    return Math.max(...[doc.documentElement,doc.querySelector('[data-chat-view]')!].map(n=>n.scrollWidth-n.clientWidth));
  });
  expect(overflow).toBeLessThanOrEqual(1);
}

export const partial = `‘注释’${address}。![img](${quote}${after}`;
export const complete = `${partial}) [Notes](docs/notes.md#L2-L4)`;
export async function checkProse(root: Locator, done: boolean) {
  await expect(root.locator('p')).toHaveCount(1);
  await expect.soft(root.locator('a[href]')).toHaveCount(1, {timeout: 1000});
  expect.soft(await root.locator('a[href]').evaluateAll(nodes => nodes.map(a => a.getAttribute('href')))).toEqual([address]);
  await expect(root.locator('img,button')).toHaveCount(0);
  await expect(root.locator('[role=link]')).toHaveCount(Number(done));
  if (done) await expect(root.locator('[role=link]')).toHaveText('Notes');
}
