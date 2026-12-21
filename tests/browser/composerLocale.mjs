// Shared by the queue and non-queue language tests. Only aggregate metrics leave the iframe.
import { expect } from '@playwright/test';

const sessionHint = {
  'zh-cn':'原生摘要完成后在原会话继续', 'zh-tw':'原生摘要完成後在原會話繼續',
  en:'Native summary; continues in the same session', ja:'要約後に同じセッションで続行', ko:'기본 요약 후 같은 세션에서 계속',
  fr:'Résumé natif puis reprise dans la même session', de:'Native Zusammenfassung; Fortsetzung in derselben Sitzung',
};

export async function localeControls(page, host, queued, model) {
  const {frame, role, send} = host;
  const input = role('composer'), meter = role('token-meter'), shell = role('composer-shell');
  const stop = queued ? frame.locator('[data-queue-action=stop]') : send;
  const receive = message => page.evaluate(m => window.oldReceive(m), message);
  const language = code => page.evaluate(code => window.chat.updateLanguage(code), code);
  await page.evaluate(model => {
    const currentNormal = {providerId:'local', providerName:'Local', modelId:'normal', displayName:model};
    const flow = {...currentNormal, displayName:'Plan', modelId:'flow'};
    window.oldReceive({type:'models/snapshot', normalModels:[currentNormal], currentNormal,
      taskFlowModels:[flow], currentTaskFlow:{enabled:true, modelId:'local/flow'}, compactionModels:[], currentCompaction:null});
  }, model);
  // Count every outgoing request after setup, including unexpected message families.
  await page.evaluate(() => {
    const port = window.ports.at(-1).host, post = port.postMessage;
    const log = window.localeActions = [];
    port.postMessage = m => { log.push(m.type); post(m); };
  });
  const verify = async (expected = []) => {
    expect(await page.evaluate(() => window.localeActions)).toEqual(expected);
    await host.verify(expected);
  };
  const state = () => frame.locator('html').evaluate((el, model) => {
    const get = role => el.querySelector(`[data-role=${role}]`), input = get('composer'), send = get('send');
    const meter = get('token-meter'), stop = el.querySelector('[data-queue-action=stop]');
    const normal = get('composer-normal-chip'), flow = get('composer-taskflow-chip');
    return {lang:el.lang, mode:send.dataset.mode, symbol:send.textContent, title:send.title, aria:send.getAttribute('aria-label'),
      inputHint:input.title, compacting:input.dataset.compacting === 'true',
      disabled:[send, input, get('attach-file'), get('token-meter-compact')].map(n => n.disabled),
      selected:input.value === 'first\nsecond' && input.selectionStart === 1 && input.selectionEnd === 7 && input.selectionDirection === 'backward',
      models:get('composer-normal-chip-name').textContent === model && get('composer-taskflow-chip-name').textContent === 'Plan',
      normal:normal.title === `${model} — local/normal`, flow:flow.title === 'Plan — local/flow',
      stop:stop?.title, stopAria:stop?.getAttribute('aria-label'), meter:meter.textContent, meterHint:meter.title,
      meterName:meter.getAttribute('aria-label') ?? meter.textContent, compact:get('token-meter-compact').textContent,
      locked:get('token-meter-wrap').classList.contains('is-disabled'), hidden:get('token-meter-wrap').hidden };
  }, model);
  async function replay(code, phase) {
    const before = await state();
    const writes = await page.evaluate(code => {
      const doc = document.querySelector('iframe').contentDocument;
      const observer = new MutationObserver(() => {});
      for (const el of doc.querySelectorAll('[data-role=send], [data-role=composer], [data-role=token-meter], .composer-model-chip, [data-queue-action=stop]')) {
        observer.observe(el, {childList:true, attributeFilter:['title','aria-label','placeholder','disabled']});
      }
      window.oldReceive({type:'i18n/update',language:code});
      const count = observer.takeRecords().length;
      observer.disconnect(); return count;
    }, code);
    const after = await state();
    const changed = Object.keys(before).filter(k => JSON.stringify(before[k]) !== JSON.stringify(after[k]));
    console.log('Z59:'+JSON.stringify({queued,phase,code,writes,changed}));
    expect.soft(changed,phase).toEqual([]);
    expect.soft(writes,phase).toBe(0);
    await verify();
    return after;
  }
  const check = async (code, words, busy) => {
    const [, working, submit, cancel, compact] = words;
    const label = queued ? submit : cancel, s = await state();
    const expected = {lang:code, mode:queued?'send':'stop', symbol:queued?'↑':'■', title:busy?working:label, aria:label,
      inputHint:busy?working:'', compacting:busy, compact, disabled:[busy,busy,busy,queued], selected:true, models:true,
      normal:true, flow:true, locked:true, hidden:false, ...(queued ? {stop:cancel,stopAria:cancel}:{}),
      ...(busy ? {meter:working,meterHint:sessionHint[code],meterName:working} : {})};
    const wrong = Object.keys(expected).filter(k => JSON.stringify(s[k]) !== JSON.stringify(expected[k]));
    if (!busy && (!s.meter.includes('25.0%') || !s.meterHint.includes('25.0%') || !s.meterName.includes('25.0%'))) wrong.push('usage');
    console.log('Z59:'+JSON.stringify({queued,code,busy,wrong}));
    expect.soft(wrong, `${code} busy=${busy}`).toEqual([]);
    await expect(send).toHaveAccessibleName(label);
    await expect(stop).toHaveAccessibleName(cancel);
    await expect(meter).toHaveAccessibleName(busy ? working : /25\.0%/);
  };
  return {input, meter, stop, shell, receive, language, state, check, replay, verify};
}

export async function composerLayout(page, host, view, queued, code, info) {
  const chip = host.role('composer-normal-chip');
  for (const width of [320,760]) for (const theme of ['light','dark']) {
    await page.evaluate(({width,theme}) => {
      document.querySelector('main').style.width = `${width}px`;
      window.chat.updateTheme(theme);
    }, {width,theme});
    await expect(host.frame.locator('html')).toHaveAttribute('data-theme', theme);
    await expect.poll(() => host.frame.locator('[data-chat-view]').evaluate(el => el.clientWidth)).toBe(width);
    await chip.hover(); await expect(chip).toBeInViewport();
    await view.meter.scrollIntoViewIfNeeded(); await expect(view.meter).toBeInViewport();
    const metrics = await view.shell.evaluate(el => {
      const doc = el.ownerDocument, root = doc.querySelector('[data-chat-view]');
      const role = name => el.querySelector(`[data-role=${name}]`);
      const input = role('composer'), send = role('send'), chip = role('composer-normal-chip');
      const label = role('composer-normal-chip-name'), meter = role('token-meter');
      const stop = el.querySelector('[data-queue-action=stop]');
      const visible = [input,send,chip,meter,role('composer-taskflow-chip'),...(stop?[stop]:[])];
      const popover = role('token-meter-popover');
      const hiddenWidth = popover.getAttribute('aria-hidden') === 'true' && getComputedStyle(popover).visibility === 'hidden'
        ? Math.max(0, Math.round(popover.getBoundingClientRect().right-root.getBoundingClientRect().right)) : 0;
      const overflow = Math.max(doc.documentElement.scrollWidth-doc.documentElement.clientWidth,
        ...visible.map(n=>Math.max(-n.getBoundingClientRect().left,n.getBoundingClientRect().right-root.clientWidth)));
      const styles = visible.map(n=>{ const s=getComputedStyle(n);return [s.fontSize,s.padding,s.borderWidth,n.offsetHeight]; });
      return {overflow,internal:root.scrollWidth-root.clientWidth,hiddenWidth,styles,
        clipped:label.scrollWidth > label.clientWidth && getComputedStyle(label).textOverflow === 'ellipsis',
        aligned:send.getBoundingClientRect().left >= chip.getBoundingClientRect().right,
        disabled:[send,input,role('attach-file')].every(n=>n.disabled),width:root.clientWidth};
    });
    console.log('Z59:'+JSON.stringify({queued,code,theme,...metrics}));
    expect.soft(metrics.overflow).toBeLessThanOrEqual(1);
    expect.soft(metrics.internal).toBeLessThanOrEqual(queued ? 1 : metrics.hiddenWidth+1);
    expect.soft(metrics).toMatchObject({width,clipped:true,aligned:true,disabled:true});
    if ((code === 'de' && width === 320 && theme === 'light') || (code === 'zh-cn' && width === 760 && theme === 'dark')) {
      await view.shell.screenshot({path:info.outputPath(`busy-${width}.png`), animations:'disabled'});
    }
  }
}
