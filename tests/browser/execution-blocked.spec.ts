import { expect, test, type Page } from '@playwright/test';
import { desktopQueue } from './desktopQueue';
import { desktop } from './executionDesktop';

test.use({ screenshot: 'off', serviceWorkers: 'block' });

// Retain the real renderer's callback to exercise delayed actions even after
// the corresponding button has disappeared. Keep no chat or file payloads.
async function setup(page: Page) {
  await page.addInitScript(() => {
    if (window === top) return;
    Object.defineProperty(window, 'startChat', { configurable: true, set(start) {
      Object.defineProperty(window, 'startChat', { value(host: any, ...rest: unknown[]) {
        const ui = start(host, ...rest), receive = ui.receive;
        let key: {queueId: string; version: number};
        const view = { manage: false, pending: [] as boolean[] };
        Reflect.set(window, 'rights', view);
        Reflect.set(window, 'request', (type: string) => host.postMessage({ type, ...key }));
        ui.receive = (m: any) => {
          if (m.type === 'queue/snapshot') {
            const {queueId, version, canManage} = m.snapshot;
            key = {queueId, version}; view.manage = canManage === true;
          }
          if (m.type === 'execution/input') view.pending.push(m.submissionPending === true);
          return receive(m);
        };
        return ui;
      }});
    }});
  });
  const ui = await desktopQueue(page, true);
  await page.evaluate(() => {
    const api = Reflect.get(window, '__TAURI_INTERNALS__'), invoke = api.invoke.bind(api);
    const state = { fault: '', reads: 0, queries: 0, stops: 0, changes: 0, watches: 0, submits: 0,
      uncertain: false, lateStop: false, returned: 0, held: false, missed: false, rotate:false, rotated:0 };
    Reflect.set(window, 'transport', state);
    api.invoke = async (cmd: string, args: any) => {
      if (cmd === 'stop_execution') {
        state.stops++;
        if (state.lateStop) await new Promise<void>(done => Reflect.set(window, 'releaseStop', done));
        state.returned++; throw 'IO';
      }
      if (cmd === 'change_queue') state.changes++;
      if (cmd === 'watch_execution') state.watches++;
      if (cmd === 'submit_execution') state.submits++;
      const result = await invoke(cmd, args);
      if (cmd === 'runtime_states' && state.rotate) {
        state.rotated++;
        return [{...result[0], generation:result[0].generation+1, execution:undefined, status:'idle'}];
      }
      if (cmd === 'submit_execution' && state.uncertain) throw 'DURABILITY_UNCERTAIN';
      if (cmd === 'lookup_submission') {
        state.queries++;
        if (state.held) await new Promise<void>(done => Reflect.set(window, 'releaseLookup', done));
        if (state.missed) return null;
      }
      if (cmd === 'load_area' && args.chatArea === 'main') {
        state.reads++;
        const q = result.queue;
        switch (state.fault) {
          case 'area': result.chatArea = 'parallel'; break;
          case 'queue': q.queueId = crypto.randomUUID(); break;
          case 'version': q.version--; break;
          case 'item': q.items[0].itemId = crypto.randomUUID(); break;
          case 'execution': q.items[0].executionId = crypto.randomUUID(); break;
          case 'empty': q.version++; q.items = []; break;
          case 'state': q.items[0].state = 'waiting'; break;
          case 'generation': q.items[0].claimGeneration = 1; break;
          case 'pending': result.queuePending = true; break;
          case 'error': throw 'READ_FAILED';
          case 'late': await new Promise<void>(done => Reflect.set(window, 'releaseRead', done)); break;
        }
      }
      return result;
    };
  });
  const {chat, action, input} = ui;
  const set = (fields: Record<string, unknown>) => page.evaluate(fields => {
    Object.assign(Reflect.get(window, 'transport'), fields);
  }, fields);
  const stats = () => page.evaluate(() => Reflect.get(window, 'transport'));
  const rights = () => chat.locator('html').evaluate(el => Reflect.get(el.ownerDocument.defaultView!, 'rights'));
  const post = (type: string) => chat.locator('html').evaluate((el, type) => Reflect.get(el.ownerDocument.defaultView!, 'request')(type), type);
  const enabled = chat.locator('[data-cli-input]'), pending = chat.locator('[data-submission-pending]');
  const read = action('reconnect');
  async function guarded(changes = 0) {
    await expect(enabled).toHaveCount(0);
    await post('queue/pause');
    expect((await stats()).changes).toBe(changes);
    expect((await rights()).manage).toBe(false);
    await expect(action('pause')).toHaveCount(0);
    await expect(action('remove')).toHaveCount(0);
  }
  await ui.send('long-title-'.repeat(24));
  await expect(action('stop')).toBeVisible();
  await input.fill('未发送草稿');
  return {...ui, set, stats, rights, post, enabled, pending, read, guarded};
}

test('Z26 R-M3 stop failure permits only a matching reread and a new explicit stop', async ({page}, info) => {
  const {input, queue, chat, action, enabled, set, read, stats, guarded, errors} = await setup(page);
  await action('stop').click();
  await guarded();
  await expect(read).toHaveAccessibleName('重新读取');
  await page.setViewportSize({width: 320, height: 760});
  await action('toggle').click(); await expect(queue.locator('li')).toBeHidden(); await action('toggle').click();
  await read.hover(); await read.focus(); await expect(read).toBeFocused(); await expect(read).toBeInViewport();
  expect(await chat.locator('html,[data-chat-view],.task-queue,.task-queue li,.task-queue__bar').evaluateAll(rows =>
    Math.max(...rows.map(el => el.scrollWidth - el.clientWidth)))).toBeLessThanOrEqual(1);
  await queue.screenshot({path:info.outputPath('read.png')});
  for (const fault of ['queue', 'version', 'item', 'execution', 'empty', 'state', 'generation', 'area', 'error', 'pending']) {
    await set({fault});
    const reads = (await stats()).reads;
    await read.press('Enter');
    await expect.poll(async () => (await stats()).reads).toBeGreaterThan(reads);
    await expect(read).toHaveAccessibleName('重新读取', {timeout: 8000});
    await guarded();
  }
  await set({fault:''}); await read.press('Enter');
  await expect(read).toHaveCount(0); await expect(enabled).toHaveCount(1);
  await expect(action('pause')).toBeVisible(); await expect(input).toHaveValue('未发送草稿');
  expect(await stats()).toMatchObject({stops:1, submits:1, changes:0, watches:1});
  await action('stop').click(); await expect.poll(async () => (await stats()).stops).toBe(2);
  expect(errors).toEqual([]);
});

test('Z26 R-M3 late lookup and stop failure never drop the pending draft marker', async ({page}) => {
  const {action, set, input, rights, enabled, pending, read, stats, errors, guarded} = await setup(page);
  await set({uncertain:true, held:true}); await input.press('Enter');
  await expect(pending).toHaveCount(1); await expect.poll(async () => (await stats()).queries).toBe(1);
  await input.fill('修改后');
  const before = (await rights()).pending.length;
  await action('stop').click(); await expect.poll(async () => (await stats()).returned).toBe(1);
  await expect(pending).toHaveCount(1);
  await set({held:false, missed:true}); await page.evaluate(() => Reflect.get(window, 'releaseLookup')());
  await guarded(); await expect(read).toBeVisible();
  await read.click(); await expect.poll(async () => (await stats()).queries).toBe(2);
  await expect(read).toBeVisible(); await guarded(); await expect(pending).toHaveCount(1);
  expect((await rights()).pending.slice(before)).not.toContain(false);
  await set({missed:false}); await read.click();
  await expect(enabled).toHaveCount(1); await expect(pending).toHaveCount(0); await expect(read).toHaveCount(0);
  await expect(input).toHaveValue('修改后');
  expect(await stats()).toMatchObject({submits:2, queries:3, stops:1, changes:0, watches:1});
  expect(errors).toEqual([]);
});

test('Z26 R-M3 a failed queue read does not disconnect a healthy channel or lose a waiting submission', async ({page}) => {
  const {input, enabled, pending, set, stats, guarded, read, errors} = await setup(page);
  await set({uncertain:true, fault:'error'}); await input.press('Enter');
  await expect(pending).toHaveCount(1); await guarded();
  await expect(read).toHaveAccessibleName('重新读取',{timeout:8000});
  for (const fault of ['pending','item','generation']) {
    await set({fault}); await read.click(); await guarded();
    await expect(read).toHaveAccessibleName('重新读取', {timeout:8000});
  }
  await input.fill('修改后'); await set({fault:''}); await read.click();
  await expect(enabled).toHaveCount(1); await expect(pending).toHaveCount(0);
  await expect(input).toHaveValue('修改后');
  expect(await stats()).toMatchObject({submits:2, queries:1, changes:0, watches:1, stops:0});
  expect(errors).toEqual([]);
});

test('Z26 R-M3 a read started before a stop failure is not confirmation', async ({page}) => {
  const {action, set, post, guarded, enabled, read, stats, errors} = await setup(page);
  await set({lateStop:true, fault:'late'});
  await action('stop').click(); await page.waitForFunction(() => !!Reflect.get(window, 'releaseStop'));
  await guarded();
  await post('queue/read'); await page.waitForFunction(() => !!Reflect.get(window, 'releaseRead'));
  await page.evaluate(() => Reflect.get(window, 'releaseStop')()); await expect(read).toBeVisible();
  await page.evaluate(() => Reflect.get(window, 'releaseRead')());
  await guarded(); await expect(read).toBeVisible();
  await set({fault:''}); await read.click(); await expect(enabled).toHaveCount(1);
  expect(await stats()).toMatchObject({stops:1, submits:1, changes:0, watches:1});
  expect(errors).toEqual([]);
});

test('Z26 R-M3 restored transport cannot accept a lookup started before the fault', async ({page}) => {
  const {action, input, set, pending, enabled, read, guarded, stats, errors} = await setup(page);
  await set({uncertain:true, held:true}); await input.press('Enter');
  await page.waitForFunction(() => !!Reflect.get(window, 'releaseLookup'));
  await action('stop').click(); await expect(read).toBeVisible();
  await read.click(); await expect(read).toHaveCount(0);
  // The old result was positive; only the lookup starting after the fresh
  // read can reconcile the original draft. Hold that second response back.
  await page.evaluate(() => Reflect.get(window, 'releaseLookup')());
  await expect.poll(async () => (await stats()).queries).toBe(2);
  await guarded(); await expect(pending).toHaveCount(1);
  await page.evaluate(() => Reflect.get(window, 'releaseLookup')());
  await expect(enabled).toHaveCount(1); await expect(pending).toHaveCount(0);
  expect(await stats()).toMatchObject({submits:2, stops:1, changes:0, watches:1});
  expect(errors).toEqual([]);
});

for (const expired of [false,true]) test(`Z26 R-M3 failed prompt stop restores only a live request, expired=${expired}`, async ({page}) => {
  const {submit, chat, push, calls, errors} = await desktop(page);
  await submit();
  await page.evaluate(() => {
    const api = Reflect.get(window, '__TAURI_INTERNALS__'), invoke = api.invoke.bind(api);
    api.invoke = async (cmd:string,args:any) => {
      const r = await invoke(cmd,args);
      if (cmd==='stop_execution') throw 'IO';
      return r;
    };
  });
  const dialog = chat.locator('.ask-modal');
  await push({type:'permission',requestId:'original',name:'Read',input:{}});
  await dialog.locator('.ask-modal__btn--ghost').click(); await expect(dialog).toHaveCount(0);
  if (expired) await push({type:'closed',requestId:'original',resolution:'expired'});
  await chat.locator('[data-queue-action=reconnect]').click();
  await expect(chat.locator('[data-cli-input]')).toHaveCount(1);
  await expect(dialog).toHaveCount(expired ? 0 : 1);
  expect((await calls()).filter(c => c.command!=='watch_execution').map(c => c.command)).toEqual(['submit_execution','stop_execution']);
  if (!expired) {
    await dialog.locator('.ask-modal__btn--cancel').click(); await expect(dialog).toHaveCount(0);
    expect((await calls()).filter(c => c.command==='answer_execution').map(c => c.args.requestId)).toEqual(['original']);
  }
  expect(errors).toEqual([]);
});

test('Z26 R-M3 same-version generation change stays read-only until its own confirmed load', async ({page}) => {
  const {set, action, finish, enabled, input, guarded, stats, errors} = await setup(page);
  await action('pause').click(); await expect(action('pause')).toHaveText('继续');
  await finish('succeeded'); await expect(action('stop')).toHaveCount(0);
  await expect.poll(async () => (await stats()).reads).toBeGreaterThanOrEqual(3);
  await set({fault:'late', rotate:true});
  await expect.poll(async () => (await stats()).rotated).toBeGreaterThan(0);
  await expect.poll(() => page.evaluate(() => !!Reflect.get(window,'releaseRead'))).toBe(true);
  await guarded(1);
  await page.evaluate(() => Reflect.get(window,'releaseRead')());
  await expect(enabled).toHaveCount(1); await expect(action('pause')).toBeVisible();
  await expect(input).toHaveValue('未发送草稿'); expect((await stats()).changes).toBe(1);
  expect(errors).toEqual([]);
});

test('Z26 R-M3 simultaneous terminal read failure cannot release a failed stop or native review', async ({page}) => {
  const {action, set, finish, enabled, guarded, stats, read, input, errors} = await setup(page);
  await action('stop').click(); await expect(read).toBeVisible();
  await set({fault:'error'}); await finish('unknown');
  await expect(read).toHaveCount(0); await guarded();
  await expect(read).toHaveAccessibleName('重新读取',{timeout:8500});
  for (const fault of ['pending','item','generation']) {
    await set({fault}); await read.click(); await guarded();
    await expect(read).toHaveAccessibleName('重新读取'); await expect(action('hold')).toHaveCount(0);
  }
  await set({fault:''}); await read.click(); await expect(action('hold')).toBeVisible();
  await expect(enabled).toHaveCount(0); await expect(input).toHaveValue('未发送草稿');
  expect(await stats()).toMatchObject({changes:0, stops:1, submits:1, watches:1}); expect(errors).toEqual([]);
});

test('Z26 R-M3 a cleared head after a failed stop still needs the original committed result', async ({page}) => {
  const {action, finish, enabled, guarded, stats, read, input, errors} = await setup(page);
  await page.evaluate(() => {
    const api = Reflect.get(window,'__TAURI_INTERNALS__'), invoke = api.invoke.bind(api);
    const claim = Reflect.get(window,'fifo').calls.find((c:any) => c.command==='submit_execution');
    const owner = Reflect.get(window,'fifo').calls.find((c:any) => c.command==='watch_execution').execution;
    const id = document.querySelector('iframe')!.contentDocument!.querySelector<HTMLElement>('[data-state=running]')!.dataset.itemId;
    api.invoke = async (cmd:string,args:any) => {
      const v=await invoke(cmd,args);
      if (cmd==='load_area' && args.projectId===claim.input.projectId && !v.queue.items.length) {
        const confirmed=Reflect.get(window,'proved');
        v.messages.push({id:`recovered:${owner.executionId}`,role:'assistant',createdAt:1,segments:[],outcome:'cancelled',
          committedItem:confirmed?id:crypto.randomUUID()});
      }
      return v;
    };
  });
  await action('stop').click(); await expect(read).toBeVisible();
  await finish('cancelled'); await expect(action('stop')).toHaveCount(0); await guarded();
  await expect(read).toHaveAccessibleName('重新读取',{timeout:8500});
  await page.evaluate(() => Reflect.set(window, 'proved', true)); await read.click();
  await expect(enabled).toHaveCount(1); await expect(read).toHaveCount(0); await expect(input).toHaveValue('未发送草稿');
  expect(await stats()).toMatchObject({changes:0, submits:1, watches:1, stops:1}); expect(errors).toEqual([]);
});

test('Z26 R-M3 stop error followed by native unknown keeps only explicit review', async ({page}) => {
  const {action, enabled, finish, stats, read, input, post, send, errors} = await setup(page);
  await send('等待项'); await input.fill('未发送草稿');
  await expect(action('remove')).toBeVisible();
  await action('stop').click(); await expect(read).toBeVisible();
  await finish('unknown'); await expect(action('hold')).toBeVisible(); await expect(read).toHaveCount(0);
  await expect(action('remove')).toHaveCount(0); await expect(action('begin')).toHaveCount(0);
  await expect(enabled).toHaveCount(0); await post('queue/pause');
  expect(await stats()).toMatchObject({stops:1, changes:0, watches:1});
  await expect(action('hold')).toHaveText('强制继续');
  await action('hold').click(); await expect(enabled).toHaveCount(1);
  await expect(action('stop')).toBeVisible();
  await expect(action('remove')).toBeVisible(); await expect(input).toHaveValue('未发送草稿');
  expect(await stats()).toMatchObject({changes:1, submits:2, stops:1});
  expect(errors).toEqual([]);
});

for (const delayed of ['stop','read']) test(`Z26 R-M3 switch areas before delayed ${delayed} returns`, async ({page}) => {
  const {action, set, stats, read, post, enabled, input, errors} = await setup(page);
  await set({lateStop:delayed==='stop', fault:'late'});
  await action('stop').click();
  if (delayed==='read') await read.click({timeout:5000});
  const release = delayed==='stop'?'releaseStop':'releaseRead';
  await page.waitForFunction(key => !!Reflect.get(window, key), release);
  await page.evaluate(() => Reflect.set(window,'oldPort',Reflect.get(document.querySelector('iframe')!.contentWindow!, 'request')));
  await page.locator('[data-area=parallel]').click(); await expect(input).toHaveValue('');
  await set({fault:''});
  await page.locator('[data-area=main]').click(); await expect(input).toHaveValue('未发送草稿');
  await expect(action('stop')).toBeVisible();
  await page.evaluate(key => { Reflect.get(window, key)(); Reflect.get(window,'oldPort')('queue/pause'); }, release);
  await expect(enabled).toHaveCount(1); await expect(read).toHaveCount(0);
  expect(await stats()).toMatchObject({submits:1, stops:1, returned:1, changes:0, watches:2});
  await post('queue/pause'); await expect(action('pause')).toHaveText('继续');
  expect((await stats()).changes).toBe(1); expect(errors).toEqual([]);
});

test('Z26 R-M3 mismatched session permanently revokes a still mounted bridge and late save', async ({page}) => {
  const {stats, errors} = await setup(page);
  // React normally replaces the document on a conversation change. Keep a
  // production history port alive across that boundary to exercise the race.
  const result = await page.evaluate(async () => {
    const path = '/src/bridge/layoutHost.ts';
    const {createLayoutHost} = await import(path);
    const api = Reflect.get(window,'__TAURI_INTERNALS__');
    const [state] = await api.invoke('runtime_states');
    const {projectId,chatArea,generation,conversationId:queueId} = state;
    const view = await api.invoke('load_area',{projectId,chatArea});
    const row = {itemId:crypto.randomUUID(),revision:1,sequence:1,state:'waiting',text:'fixture',attachments:[]};
    view.queue.items = [row]; view.queue.paused = 'manual';
    const v = view.queue.version;
    const local = {...state, status:'idle',execution:undefined};
    const host = createLayoutHost('zh-cn', () => {});
    let update: any, manage = false, enabled = false;
    const port = host.history(view, (m:any) => {
      if (m.type==='queue/snapshot') manage = !!m.snapshot.canManage;
      if (m.type==='execution/input') enabled = m.enabled;
    }, local, (fn:any) => {update=fn;}, {});
    let writes = 0, reads = 0, resolve!: () => void;
    const invoke = api.invoke.bind(api);
    api.invoke = async (cmd:string,args:any) => {
      if (cmd==='change_queue') {
        if (++writes===1 && args.change.action==='begin') { row.state='editing';row.revision++;view.queue.version++; }
        return;
      }
      if (cmd==='load_area') {
        if (++reads===2) await new Promise<void>(done => {resolve=done;});
        return structuredClone(view);
      }
      return invoke(cmd,args);
    };
    const tick = () => new Promise(done => setTimeout(done,0));
    port.postMessage({type:'webview/ready'});
    port.postMessage({type:'queue/edit',queueId,action:'begin',itemId:row.itemId,revision:1});
    await tick();
    const before = [enabled, manage, writes, reads];
    port.postMessage({type:'queue/read'});
    port.postMessage({type:'queue/edit',queueId,action:'save',itemId:row.itemId,revision:2,text:'edited',attachments:[]});
    update({...local, generation:generation+1, conversationId:crypto.randomUUID()});
    const revoked = [enabled, manage];
    port.postMessage({type:'queue/pause',queueId,version:v+1});
    resolve(); await tick();
    update({...local, generation:generation+2, queueVersion:v+1});
    port.postMessage({type:'queue/read'}); await tick();
    port.postMessage({type:'queue/edit',queueId,action:'remove',itemId:row.itemId,revision:2});
    port.dispose(); await tick(); api.invoke=invoke;
    return {before,revoked,after:[enabled,manage,writes,reads]};
  });
  expect(result).toEqual({before:[true,true,1,1],revoked:[false,false],after:[false,false,1,2]});
  expect((await stats()).changes).toBe(0); expect(errors).toEqual([]);
});
