import { expect, test, type Page } from '@playwright/test';
import { languages } from '../../src/i18n/index.ts';
import { desktopQueue } from './desktopQueue';

type Field = 'composer' | 'resend';
type Platform = 'mac' | 'fallback' | 'other';

// Use the desktop queue for the main input. Only the offline desktop sample has
// a resend editor. Observe the renderer port synchronously, never retain text.
async function inputs(page: Page, field: Field, platform: Platform = 'mac') {
  await page.addInitScript(platform => {
    if (window === top) return;
    Object.defineProperties(navigator, {
      platform: { value: platform === 'mac' ? 'Win32' : 'MacIntel' },
      userAgentData: { value: platform === 'fallback' ? undefined : { platform: platform === 'mac' ? 'macOS' : 'Windows' } },
    });
    Object.defineProperty(window, 'startChat', { configurable:true, set(start) {
      Object.defineProperty(window, 'startChat', { value(host:any, ...args:unknown[]) {
        const post = host.postMessage;
        const counts = { composer:0, resend:0, breaks:0, invalid:0, isolated:false };
        Reflect.set(window,'imeCounts',counts);
        Reflect.set(window,'imeSignal',args[1]);
        document.addEventListener('input', e => {
          if ((e as InputEvent).inputType === 'insertLineBreak') counts.breaks++;
        }, true);
        const ui = start(host,...args);
        Reflect.set(window,'imeReceive',ui.receive);
        Reflect.set(window,'imeLocalModel',() => {
          const model = {providerId:'local',providerName:'Local',modelId:'sample',displayName:'local-model-'.repeat(12)};
          ui.receive({type:'models/snapshot',normalModels:[model],taskFlowModels:[model],currentNormal:model});
        });
        host.postMessage = (m:any) => {
          if (m.type === 'queue/submit' || m.type === 'user/resend') {
            const main = m.type === 'queue/submit';
            counts[main ? 'composer' : 'resend']++;
            if (main ? !m.queueId : m.id !== document.querySelector<HTMLElement>('[data-role=user]')?.dataset.id) counts.invalid++;
            // A synchronous negative receipt keeps matrix rows independent of
            // execution, without remounting the document between keystrokes.
            if (counts.isolated) {
              if (main) ui.receive({type:'queue/receipt',accepted:false,kind:'saved',queueId:m.queueId,
                submissionId:m.submissionId,draftRevision:m.draftRevision});
              else ui.receive({type:'chat/running',running:false});
              return;
            }
          }
          return post(m);
        };
        return ui;
      }});
    }});
  }, platform);
  const chat = page.frameLocator('iframe');
  const draft = chat.locator('[data-role=composer]'), row = chat.locator('[data-role=user]');
  const trigger = row.locator('.userMessageActions_07S1Yg .userMessageActionBtn_07S1Yg'), editor = row.locator('textarea');
  const buttons = row.locator('.userMessageResendToolbar_07S1Yg button');
  const errors:string[] = [];
  page.on('pageerror', e => errors.push(e.name));
  if (field === 'composer') {
    await desktopQueue(page, true);
  } else {
    await page.setViewportSize({ width:1310, height:920 });
    await page.goto('/');
    await page.locator('.welcome button').click();
    await page.locator('dialog .dialog-row').first().click();
    await expect(chat.locator('html')).toHaveAttribute('lang','zh-cn');
    await draft.fill('original'); await draft.press('Enter');
    await expect(row).toHaveText('original'); await expect(draft).toHaveValue('');
    await chat.locator('[data-queue-action=stop]').click();
    await expect(chat.locator('[data-role=task-queue]')).toBeHidden();
    await draft.fill('other\ndraft');
    await row.hover(); await trigger.press('Enter'); await expect(editor).toBeFocused();
  }
  const input = field === 'composer' ? draft : editor;
  await input.fill('abcd');
  await input.evaluate((el:HTMLTextAreaElement) => {
    el.setSelectionRange(4,4);
    Object.assign(Reflect.get(window,'imeCounts'),{ composer:0, resend:0, breaks:0, invalid:0 });
  });
  const stats = () => draft.evaluate(() => {
    const {composer,resend,breaks,invalid} = Reflect.get(window,'imeCounts');
    return {composer,resend,breaks,invalid};
  });
  return {chat,draft,row,trigger,editor,buttons,input,stats,errors};
}

for (const field of ['composer','resend'] as const) {
  for (const edit of [false,true]) test(`Z44 ${field} real left then ${edit?'type then ':''}Enter`, async ({page},info) => {
    const {draft,row,input,stats,errors,chat} = await inputs(page,field);
    await input.press('ArrowLeft');
    expect(await input.evaluate((el:HTMLTextAreaElement) => [el.selectionStart,el.selectionEnd])).toEqual([3,3]);
    if (edit) await input.press('x');
    await input.press('Enter');
    const observed = await stats();
    const newline = await input.count() ? (await input.inputValue()).includes('\n') : false;
    if (!edit) {
      console.log(`Z44 ${field} at=3 sends=${observed[field]} breaks=${observed.breaks} newline=${newline}`);
      await chat.locator('[data-chat-view]').screenshot({path:info.outputPath(`${field}-left.png`)});
    }
    expect({...observed,newline}).toEqual({composer:0,resend:0,[field]:1,breaks:0,invalid:0,newline:false});
    if (field === 'composer') {
      await expect(draft).toHaveValue('');
      await expect(chat.locator('[data-role=task-queue]')).toContainText(edit?'abcxd':'abcd');
      expect(await page.evaluate(() => Reflect.get(window,'fifo').calls.filter((c:any)=>c.command==='submit_execution').length)).toBe(1);
    } else {
      await expect(input).toHaveCount(0); await expect(row).toHaveText('original');
      await expect(draft).toHaveValue('other\ndraft');
    }
    expect(errors).toEqual([]);
  });

  test(`Z44 ${field} stationary candidate consumes Enter once, real motion sends`, async ({page}) => {
    const {input,stats,errors} = await inputs(page,field);
    // Native editing/default actions, synthetic composition and timestamps.
    // Exercise the trailing input some browsers emit after compositionend.
    await input.evaluate(el => {
      const at = (e:Event, value:number) => Object.defineProperty(e,'timeStamp',{value});
      const times = [1099,2098,3099,4098];
      el.addEventListener('keydown', e => at(e,times.shift()!), {capture:true});
      const compose = (t:number) => {
        el.dispatchEvent(at(new CompositionEvent('compositionstart',{bubbles:true}),t-10));
        el.dispatchEvent(at(new CompositionEvent('compositionend',{bubbles:true}),t));
        el.dispatchEvent(at(new InputEvent('input',{bubbles:true,inputType:'insertCompositionText'}),t+1));
      };
      Reflect.set(window,'imeCommit',compose); compose(100);
    });
    await input.press('ArrowRight'); await input.press('Enter');
    await expect(input).toHaveValue('abcd');
    expect(await stats()).toEqual({composer:0,resend:0,breaks:0,invalid:0});
    await input.evaluate(()=>Reflect.get(window,'imeCommit')(2100));
    await input.press('ArrowLeft');
    expect(await input.evaluate((el:HTMLTextAreaElement)=>[el.selectionStart,el.selectionEnd])).toEqual([3,3]);
    await input.press('Enter');
    expect(await stats()).toEqual({composer:0,resend:0,[field]:1,breaks:0,invalid:0});
    expect(errors).toEqual([]);
  });

  test(`Z44 ${field} pointer and held Enter cannot keep a candidate or repeat a submit`, async ({page}) => {
    const {input,draft,stats,errors} = await inputs(page,field);
    await input.evaluate((el:HTMLTextAreaElement) => {
      Reflect.get(window,'imeCounts').isolated = true;
      const at = (e:Event,value:number) => Object.defineProperty(e,'timeStamp',{value});
      el.dispatchEvent(at(new CompositionEvent('compositionend'),500));
      el.dispatchEvent(at(new KeyboardEvent('keydown',{key:'ArrowDown'}),600));
      el.addEventListener('keydown', e => at(e,700), {capture:true});
    });
    await input.click();
    await input.evaluate((el:HTMLTextAreaElement)=>el.setSelectionRange(4,4));
    await page.keyboard.down('Enter');
    if (field==='composer') {
      await page.keyboard.down('Enter');
      await expect(draft).toHaveValue('abcd');
    }
    await page.keyboard.up('Enter');
    expect(await stats()).toEqual({composer:0,resend:0,[field]:1,breaks:0,invalid:0});
    expect(errors).toEqual([]);
  });

  test(`Z44 ${field} Shift+Enter inserts exactly one newline`, async ({page}) => {
    const {input,stats,errors} = await inputs(page,field);
    await input.press('ArrowLeft'); await input.press('Shift+Enter');
    await expect(input).toHaveValue('abc\nd');
    expect(await stats()).toEqual({composer:0,resend:0,breaks:1,invalid:0});
    expect(errors).toEqual([]);
  });

  for (const platform of ['mac','fallback','other'] as const) test(`Z44 ${field} ${platform} candidate windows and composition`, async ({page}) => {
    const {draft,stats,errors} = await inputs(page,field,platform);
    // Control event timestamps, not timers. A synthetic key has no default DOM
    // action, so observe preventDefault as well as the actual outbound ports.
    const results = await draft.evaluate((composer:HTMLTextAreaElement,{field,platform}) => {
      const counts = Reflect.get(window,'imeCounts'); counts.isolated = true;
      const row = document.querySelector<HTMLElement>('[data-role=user]');
      const results: {name:string; sends:number; prevented:boolean; closed:boolean}[] = [];
      const cases = platform === 'mac' ? [
        'active','escape-ime','composing','229','prevented','repeat','shift','ordinary','ctrl','meta',
        'candidate','once','two-arrows','start-moved','end-moved','new-composition','input','other-key',
        'blur','pointer','pointer-before','edge-one','edge-two','expired-one','expired-two','backwards',
      ] : ['candidate','ordinary'];
      for (const name of cases) {
        if (field==='resend' && !row?.querySelector('textarea')) row!.querySelector<HTMLButtonElement>('.userMessageActions_07S1Yg .userMessageActionBtn_07S1Yg')!.click();
        const el = field==='composer' ? composer : row!.querySelector('textarea')!;
        el.focus(); el.value = 'abcd'; el.setSelectionRange(1,3,'backward');
        const before = counts[field];
        const event = (e:Event, at:number) => {
          Object.defineProperty(e,'timeStamp',{value:at});
          return !el.dispatchEvent(e);
        };
        const compose = (type:string,at:number) => event(new CompositionEvent(type,{bubbles:true}),at);
        const key = (key:string,at:number,init:KeyboardEventInit={}) => {
          const e = new KeyboardEvent('keydown',{key,bubbles:true,cancelable:true,...init});
          if (name==='229') Object.defineProperty(e,'keyCode',{value:229});
          if (name==='prevented') e.preventDefault();
          return event(e,at);
        };
        const pointer = () => el.dispatchEvent(new PointerEvent('pointerdown',{bubbles:true}));
        const ime = name==='active' || name==='escape-ime';
        const first = name==='edge-one'?1000:name==='expired-one'?1001:999;
        const second = name==='edge-two'?1000:name==='expired-two'?1001:name==='backwards'?-1:999;
        if (ime) compose('compositionstart',100);
        else if (!['ordinary','ctrl','meta','229','composing','prevented','repeat'].includes(name)) {
          compose('compositionstart',100); compose('compositionend',200);
          if (name==='pointer-before') pointer();
          if (name==='two-arrows') key('ArrowDown',300);
          key('ArrowRight',200+first);
          if (name==='start-moved') el.setSelectionRange(2,3);
          if (name==='end-moved') el.setSelectionRange(1,2);
          if (name==='blur') { el.blur(); el.focus(); }
          if (name==='pointer') pointer();
          if (name==='other-key') key('a',1200);
          if (name==='new-composition') { compose('compositionstart',1200); compose('compositionend',1300); }
          if (name==='input') { el.value='dcba'; el.setSelectionRange(1,3); el.dispatchEvent(new InputEvent('input',{inputType:'insertText'})); }
          if (name==='once') key('Enter',1200);
        } else if (name==='ordinary') key('ArrowUp',1200);
        const prevented = key(name==='escape-ime'?'Escape':'Enter',200+first+second,{
          shiftKey:name==='shift',ctrlKey:name==='ctrl',metaKey:name==='meta',repeat:name==='repeat',isComposing:name==='composing',
        });
        results.push({name,sends:counts[field]-before,prevented,closed:!el.isConnected});
        if (ime) compose('compositionend',2300);
        el.blur();
      }
      return results;
    }, {field,platform});
    for (const {name,...observed} of results) {
      const native = ['active','escape-ime','composing','229','shift'].includes(name);
      const confirm = platform!=='other' && ['candidate','two-arrows'].includes(name);
      const sends = native || confirm || name==='repeat' || name==='prevented' ? 0 : 1;
      expect.soft(observed,name).toEqual({sends,prevented:!native,closed:field==='resend' && sends===1});
    }
    expect(await stats()).toMatchObject({[field==='composer'?'resend':'composer']:0,invalid:0,breaks:0});
    if (field==='resend') await expect(draft).toHaveValue('other\ndraft');
    expect(errors).toEqual([]);
  });
}

test('Z44 composition belongs to one field; disposed editors cannot post or cancel', async ({page}) => {
  const {draft,editor,buttons,row,trigger,stats,errors} = await inputs(page,'resend');
  await editor.evaluate((el:HTMLTextAreaElement) => {
    Reflect.get(window,'imeCounts').isolated = true;
    el.dispatchEvent(new CompositionEvent('compositionstart',{bubbles:true}));
    document.querySelector('[data-role=composer]')!.dispatchEvent(new KeyboardEvent('keydown',{key:'Enter',cancelable:true,bubbles:true}));
    el.dispatchEvent(new KeyboardEvent('keydown',{key:'Enter',cancelable:true,bubbles:true}));
    el.dispatchEvent(new CompositionEvent('compositionend',{bubbles:true}));
  });
  expect(await stats()).toEqual({composer:1,resend:0,invalid:0,breaks:0});
  const stale = await editor.elementHandle(), oldSend = await buttons.first().elementHandle();
  await buttons.last().click(); await expect(row).toHaveText('original');
  await trigger.press('Enter'); await expect(editor).toBeFocused();
  await stale!.evaluate(el => {
    for (const key of ['Escape','Enter']) el.dispatchEvent(new KeyboardEvent('keydown',{key,bubbles:true,cancelable:true}));
  });
  await oldSend!.evaluate(el => (el as HTMLButtonElement).click());
  await expect(editor).toBeFocused(); await expect(editor).toHaveValue('original');
  expect(await stats()).toEqual({composer:1,resend:0,invalid:0,breaks:0});
  await editor.press('Enter');
  expect(await stats()).toEqual({composer:1,resend:1,invalid:0,breaks:0});
  await expect(draft).toHaveValue('other\ndraft'); expect(errors).toEqual([]);
});

test('Z44 switch area retires both key listeners and does not replay a candidate',async ({page}) => {
  const {draft,editor,chat,errors} = await inputs(page,'resend');
  await editor.evaluate(el => {
    const inputs = [el,document.querySelector('[data-role=composer]')!];
    for (const input of inputs) {
      input.dispatchEvent(new CompositionEvent('compositionend'));
      input.dispatchEvent(new KeyboardEvent('keydown',{key:'ArrowDown'}));
    }
    const counts = Reflect.get(window,'imeCounts');
    Reflect.set(parent,'oldCounts',counts);
    // An abort listener runs before the old iframe is removed. A late key
    // delivered here must not even reach the old renderer port.
    Reflect.get(window,'imeSignal').addEventListener('abort',()=>{
      for (const input of inputs) {
        input.dispatchEvent(new KeyboardEvent('keydown',{key:'Enter',cancelable:true}));
        input.dispatchEvent(new KeyboardEvent('keydown',{key:'Enter',cancelable:true}));
      }
      Reflect.set(parent,'retired',true);
    });
  });
  await page.locator('[data-area=parallel]').click(); await expect(draft).toHaveValue('');
  await expect(chat.locator('[data-role=user]')).toHaveCount(0);
  await page.locator('[data-area=main]').click(); await expect(draft).toHaveValue('other\ndraft');
  expect(await page.evaluate(()=>Reflect.get(window,'retired'))).toBe(true);
  expect(await page.evaluate(()=>Reflect.get(window,'oldCounts'))).toMatchObject({composer:0,resend:0});
  await expect(editor).toHaveCount(0); await draft.press('Enter');
  await expect(chat.locator('[data-role=user]')).toHaveCount(2); expect(errors).toEqual([]);
});

for (const type of ['session/init','messages/truncate','messages/dropHead']) {
  test(`Z44 ${type} retires a removed resend editor`, async ({page}) => {
    const {draft,editor,buttons,stats,errors} = await inputs(page,'resend');
    const stale = await editor.elementHandle(), send = await buttons.first().elementHandle();
    await editor.evaluate((el,type) => {
      Reflect.get(window,'imeCounts').isolated = true;
      el.dispatchEvent(new CompositionEvent('compositionstart'));
      Reflect.get(window,'imeReceive')({type,replace:true,messages:[],fromIndex:0,count:1});
    },type);
    await expect(editor).toHaveCount(0);
    await stale!.evaluate(el => {
      el.dispatchEvent(new CompositionEvent('compositionend'));
      el.dispatchEvent(new KeyboardEvent('keydown',{key:'Enter',cancelable:true}));
    });
    await send!.evaluate(el => (el as HTMLButtonElement).click());
    expect(await stats()).toEqual({composer:0,resend:0,invalid:0,breaks:0});
    await expect(draft).toHaveValue('other\ndraft'); expect(errors).toEqual([]);
  });
}

for (const language of Object.keys(languages)) test(`Z44 editor layout ${language}`,async ({page},info) => {
  const {chat,draft,row,trigger,editor,buttons,stats,errors} = await inputs(page,'resend');
  const long = 'Editing a long line · '.repeat(6)+'\nsecond line';
  await editor.fill(long);
  await editor.evaluate((el:HTMLTextAreaElement) => {el.dataset.kept='true';el.setSelectionRange(1,4,'backward');});
  await page.locator('.gear-anchor > button').press('Enter');
  await page.locator('[data-menu=settings]').press('Enter');
  await page.locator('[data-preference=language]').selectOption(language);
  await expect(chat.locator('html')).toHaveAttribute('lang',language);
  await page.keyboard.press('Escape');
  await expect(editor).toHaveAttribute('data-kept','true');
  expect(await editor.evaluate((el:HTMLTextAreaElement)=>[el.selectionStart,el.selectionEnd,el.selectionDirection])).toEqual([1,4,'backward']);
  await draft.evaluate(()=>Reflect.get(window,'imeLocalModel')());
  await expect(chat.locator('[data-role=composer-normal-chip-name]')).toHaveText('local-model-'.repeat(12));
  const send = chat.locator('[data-role=send]');
  for (const width of [760,320]) for (const theme of ['light','dark'] as const) {
    await page.setViewportSize({width:width===320?320:1310,height:960}); await page.emulateMedia({colorScheme:theme});
    await expect(chat.locator('html')).toHaveAttribute('data-theme',theme);
    await expect.poll(()=>chat.locator('[data-chat-view]').evaluate(el=>el.clientWidth)).toBe(width);
    await editor.hover(); await editor.focus(); await expect(editor).toHaveValue(long);
    for (const button of [buttons.first(),buttons.last(),send]) {
      await button.hover(); await expect(button).toHaveAccessibleName(/.+/);
      await expect(button).toBeInViewport({ratio:1}); await expect(button).toBeEnabled();
    }
    const metrics = await draft.evaluate(el => {
      const css=(selector:string)=>getComputedStyle(document.querySelector(selector)!);
      const editor=css('.userMessageResendTextarea_07S1Yg'),box=css('.userMessageResendEditor_07S1Yg');
      const bar=css('.userMessageResendToolbar_07S1Yg'),icon=css('.userMessageResendIcon_07S1Yg');
      const input=getComputedStyle(el),composer=css('.composer-box');
      const elements=document.querySelectorAll('html,body,[data-chat-view],[data-role=messages],[data-role=user],.userMessageResendEditor_07S1Yg,.userMessageResendToolbar_07S1Yg,.composer-box,.composer-toolbar,textarea');
      return {overflow:Math.max(...[...elements].map(n=>n.scrollWidth-n.clientWidth)),font:[input.fontSize,editor.fontSize],
        padding:[input.padding,editor.padding,composer.padding,box.padding],border:[composer.borderTopWidth,box.borderTopWidth,icon.borderTopWidth],
        align:[bar.alignItems,bar.justifyContent],height:icon.height};
    });
    expect(metrics.overflow).toBeLessThanOrEqual(1); expect(metrics.font[0]).toBe(metrics.font[1]);
    expect(metrics.align).toEqual(['center','flex-end']); expect(metrics.border).toEqual(['1px','1px','1px']);
    expect(metrics.height).toBe('22px');
    if ((language==='de' && theme==='light' && width===320) || (language==='zh-cn' && theme==='dark' && width===760)) {
      console.log(`Z44 width=${width} ${JSON.stringify(metrics)}`);
      await chat.locator('[data-chat-view]').screenshot({path:info.outputPath(`edit-${width}.png`)});
    }
  }
  await editor.press('Escape'); await expect(trigger).toBeFocused();
  await trigger.press('Space'); await expect(editor).toHaveValue('original');
  await buttons.last().press('Enter'); await expect(trigger).toBeFocused();
  await expect(row).toHaveText('original'); await expect(draft).toHaveValue('other\ndraft');
  expect(await stats()).toEqual({composer:0,resend:0,invalid:0,breaks:0}); expect(errors).toEqual([]);
});

// Control event timestamps, not the renderer clock. An arrow does not renew
// compositionend. Only native keyboard actions below can move the caret by default.
for (const field of ['composer', 'resend'] as const) {
  test(`Z69 ${field} two independent IME windows and Escape`, async ({page}) => {
    const {draft, stats, errors} = await inputs(page, field);
    const results = await draft.evaluate((composer: HTMLTextAreaElement, field) => {
      const counts = Reflect.get(window, 'imeCounts');
      counts.isolated = true;
      const row = document.querySelector('[data-role=user]');
      const cases = [];
      function probe(name: string, first = 999, second = 999, modifier: KeyboardEventInit = {}) {
        if (field === 'resend' && !row?.querySelector('textarea')) {
          row!.querySelector<HTMLButtonElement>('.userMessageActions_07S1Yg .userMessageActionBtn_07S1Yg')!.click();
        }
        const el = field === 'composer' ? composer : row!.querySelector('textarea')!;
        el.focus(); el.value = 'abcd'; el.setSelectionRange(1, 3, 'backward');
        const before = counts[field], breaks = counts.breaks;
        const fire = (event: Event, at: number) => {
          Object.defineProperty(event, 'timeStamp', {value: at});
          return !el.dispatchEvent(event);
        };
        const key = (key: string, at: number, options: KeyboardEventInit = {}) =>
          fire(new KeyboardEvent('keydown', {key, bubbles: true, cancelable: true, ...options}), at);
        fire(new CompositionEvent('compositionstart', {bubbles: true}), 100);
        if (name !== 'escape-active') {
          fire(new CompositionEvent('compositionend', {bubbles: true}), 200);
          if (name === 'repeat') key('ArrowDown', 900);
          if (name !== 'escape-end') key('ArrowRight', 200 + first, modifier);
          if (name === 'moved-start') el.setSelectionRange(2, 3);
          if (name === 'moved-end') el.setSelectionRange(1, 2);
        }
        const prevented = key(name.startsWith('escape') ? 'Escape' : 'Enter', 200 + first + second);
        const result = {name, first, second, prevented, closed: !el.isConnected,
          sends: counts[field] - before, breaks: counts.breaks - breaks, newline: el.value.includes('\n')};
        if (name === 'escape-active') fire(new CompositionEvent('compositionend'), 2300);
        el.blur();
        return result;
      }
      for (const delay of [999, 1000, 1001]) {
        cases.push(probe('first', delay, 1), probe('second', 1, delay), probe('repeat', delay, 1));
      }
      for (const key of ['ctrlKey', 'metaKey', 'altKey', 'shiftKey']) cases.push(probe(key, 999, 999, {[key]: true}));
      for (const name of ['moved-start', 'moved-end', 'escape-active', 'escape-end', 'escape-arrow']) cases.push(probe(name));
      return cases;
    }, field);
    expect(results).toHaveLength(18);
    for (const {name, first, second, ...actual} of results) {
      const escape = name.startsWith('escape');
      const cancel = field === 'resend' && escape && name !== 'escape-active';
      const sends = Number(!escape && (first >= 1000 || second >= 1000 || name.startsWith('moved')));
      expect(actual, `${field} ${name} ${first}/${second}`).toEqual({
        prevented: !escape || cancel, closed: cancel || (field === 'resend' && sends === 1),
        sends, breaks: 0, newline: false,
      });
    }
    expect(await stats()).toEqual({composer: 0, resend: 0, [field]: 8, breaks: 0, invalid: 0});
    if (field === 'resend') await expect(draft).toHaveValue('other\ndraft');
    expect(errors).toEqual([]);
    console.log('Z69:' + JSON.stringify({field, results}));
  });

  test(`Z69 ${field} native motion then stationary edge arrow`, async ({page}) => {
    const {input, draft, stats, errors} = await inputs(page, field);
    await input.evaluate((el: HTMLTextAreaElement) => {
      el.setSelectionRange(3, 3);
      const times = [300, 1199, 2198];
      el.addEventListener('keydown', e => Object.defineProperty(e, 'timeStamp', {value: times.shift()}), {capture: true});
      const event = new CompositionEvent('compositionend', {bubbles: true});
      Object.defineProperty(event, 'timeStamp', {value: 200});
      el.dispatchEvent(event);
      el.addEventListener('keydown', e => {
        if (e.key === 'Enter') Reflect.set(window, 'edgePrevented', e.defaultPrevented);
      });
    });
    for (let i = 0; i < 2; i++) {
      await input.press('ArrowRight');
      expect(await input.evaluate((el: HTMLTextAreaElement) => [el.selectionStart, el.selectionEnd])).toEqual([4, 4]);
    }
    await input.press('Enter');
    expect(await draft.evaluate(() => Reflect.get(window, 'edgePrevented'))).toBe(true);
    await expect(input).toBeFocused(); await expect(input).toHaveValue('abcd');
    expect(await stats()).toEqual({composer: 0, resend: 0, breaks: 0, invalid: 0});
    expect(errors).toEqual([]);
  });
}
