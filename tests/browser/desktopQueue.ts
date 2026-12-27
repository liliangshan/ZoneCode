import { expect, type Page } from '@playwright/test';

/** Exercise desktop IPC through the real shared iframe; the native OS-pipe suite verifies actual scheduling. */
export async function desktopQueue(page: Page, stable: boolean | 'draft' = false, options: {
  language?: string; imageRecovery?: 'claim' | 'settlement' | 'held'; contextGeneration?: number; modelLabel?: string;
} = {}) {
  const errors: string[] = [];
  page.on('pageerror', error => errors.push(error.message));
  await page.addInitScript(({stable, language, imageRecovery, contextGeneration, modelLabel}) => {
    if (top !== window) return;
    const projectId = crypto.randomUUID(), providerId = crypto.randomUUID(), revision = crypto.randomUUID();
    const queueId = crypto.randomUUID(), chatArea = 'main', generation = 9;
    const target = { projectId, chatArea, generation, queueId };
    const items: any[] = [], calls: any[] = [];
    let version = 1, paused: string | null = null, sequence = 0;
    let latest: any, channel: any, execution: any, lost = false, rejectEdit = false, missed = false;
    const messages: any[] = [];
    // Optional native-shaped view. Keep legacy snapshots for the existing FIFO cases.
    const terminal: any[] = [];
    let batchId = '', nextNumber = 1;
    function batchSnapshot() {
      if (!batchId) return;
      const rows = [...terminal, ...items].map(item=>({itemId:item.itemId, number:item.number, title:item.text, state:item.state,
        ...(item.settled && Reflect.get(window,'fifo').fullDetails ? {terminalExecutionId:item.executionId} : {}),
        attachmentCount:0, canReadDetail:!!item.settled, ...(item.state==='succeeded'?{resultPreview:`已处理：${item.text}`,previewTruncated:false}:{})}));
      const completed = rows.filter(row=>row.state==='succeeded').length;
      return {format:1,atVersion:version,id:batchId,rows,completed,total:rows.length,currentItemId:items[0]?.itemId,
        phase:items.length ? (paused?'paused':'active') : completed===rows.length?'succeeded':'ended'};
    }
    Object.defineProperty(navigator,'clipboard',{configurable:true,value:{writeText:async (text:string)=>{Reflect.get(window,'fifo').copied=text;}}});
    /** Generate synthetic desktop facts only for this target. No provider or project is opened. */
    let activity: any, loads = 0, polls = 0;
    const backlog: any[] = [];
    function tick(time: number, seq: number, elapsedMs: number, extra: object = {}, pollOnly = false) {
      const candidate = { ...target, itemId: items[0].itemId, executionId: execution.executionId,
        lastModelResponseAtMs: time, activitySeq: seq, elapsedMs, clockRevision: 1, counting: true, ...extra };
      if (!Object.keys(extra).length && (!activity || seq > activity.activitySeq)) activity = candidate;
      if (!pollOnly) {
        const packet = { owner: execution, sequence: backlog.length + 1, activity: candidate, event: { type: 'text', segment: 0, delta: 'x' } };
        backlog.push(packet);
        channel.onmessage(packet);
      }
    }
    let pendingEdit: {items:typeof items;version:number;editor:string} | undefined;
    let confirmedEditor: string | undefined;
    let system: any, pendingImage: {items: typeof items; version: number} | undefined;
    function failImage() {
      const taskId = crypto.randomUUID(), executionId = crypto.randomUUID();
      const scope = {projectId, chatArea, queueId, contextGeneration: 0};
      const recorded = imageRecovery !== 'claim';
      const model = 'fixture-'.repeat(20);
      const row = {itemId: crypto.randomUUID(), imageTaskId: taskId, executionId, sequence: ++sequence,
        state: 'dispatching', text: `failed · 0 · ${model} · 512x512`, revision: 1, attachments: []};
      if (recorded) messages.push({id: `image-result-${taskId}`, role: 'user', createdAt: Date.now(), segments: [],
        imageResult: {scope, taskId, model, size: '512x512', status: 'failed', error: 'IMAGE_DOWNLOAD_FAILED', images: []}});
      if (imageRecovery !== 'held') pendingImage = {items: recorded ? [row] : [], version: version + Number(recorded)};
      version += 2;
      paused = 'unknown';
      items.push({...row, state: 'unknown', revision: 2, claimGeneration: target.generation});
      system.onmessage({type: 'imageDeliveryFailed'});
    }
    function state() {
      if (pendingImage) return [{projectId, chatArea, conversationId: queueId, generation: target.generation,
        pid: null, cwd: '/work/site', executionReady: false, failure: 'preparation', status: 'failed',
        recoveryPending: true, queueVersion: pendingImage.version}];
      if(pendingEdit)return [{projectId,chatArea,generation:target.generation,pid:null,cwd:'/work/site',executionReady:false,
        failure:'preparation',status:'failed',recoveryPending:true,queueVersion:pendingEdit.version}];
      const held = imageRecovery === 'held' && items[0]?.state === 'unknown';
      return [{ projectId, chatArea, contextGeneration, ...(stable ? {conversationId:queueId}:{}), generation: target.generation, pid: 913, cwd: '/work/site', executionReady: true, failure: null, activity,
        status: execution ? 'running' : 'idle', execution, queueVersion: version,
        ...(held ? {outcome:'unknown', execution:{projectId,chatArea,generation,executionId:items[0].executionId}} : {}) }];
    }
    /** Make a new head visible only after the test explicitly releases the prior one. */
    function claim() {
      if (execution || paused || items[0]?.state !== 'waiting') return;
      execution = { projectId, chatArea, generation: target.generation, executionId: crypto.randomUUID() };
      Object.assign(items[0], { executionId: execution.executionId, state: 'running' });
    }
    /** Provide a committed snapshot before notifying the renderer, including a duplicated late terminal. */
    function finish(outcome: string) {
      const owner = execution, terminalSeq = backlog.length + 1;
      activity = undefined; backlog.length = 0;
      if (outcome === 'unknown') { paused = 'unknown'; items[0].state = 'unknown'; }
      else {
        const done = items.shift();
        if (batchId) terminal.push({...done,state:outcome,settled:true});
        if (outcome === 'failed') paused = 'failed';
      }
      execution = undefined; version++; claim();
      const packet = { owner, sequence: terminalSeq, event: { type: 'terminal', outcome } };
      channel.onmessage(packet); channel.onmessage(packet);
    }
    Object.assign(window, { isTauri: true, fifo: { calls, finish, tick, counters: () => ({loads,polls,version}), current: () => structuredClone(activity), miss: () => { missed = true; }, lose: () => { lost = true; }, conflict: () => { rejectEdit = true; } },
      __TAURI_INTERNALS__: { transformCallback: () => 1, unregisterCallback: () => {},
        /** Validate exact identities and reject a stale edit instead of changing a different row. */
        async invoke(command: string, args: any) {
          if (command === 'watch_system' && imageRecovery) {
            system = args.events;
            Reflect.get(window, 'fifo').failImage = failImage;
            return;
          }
          if (command === 'list_projects') return { systemEvents: !!imageRecovery, projects: [{ projectId, displayName: '隔离项目', path: '/work/site', state: 'open', runtimes: state() }], setup: { finished: true } };
          if (command === 'list_files' && args.projectId === projectId && args.path === '') return [];
          if (command === 'runtime_states') { polls++; return state(); }
          if (command === 'load_area') loads++;
          if (command === 'load_preferences') return language ? {theme:'system',language,size:'normal',uiFont:'system',chatFont:'inherit'} : null;
          if (command === 'save_preferences') return;
          if (command === 'list_providers') return [{ id: providerId, revision, protocol: 'anthropic', models: ['local/model'], defaultModel: 'local/model', enabled: true, name: '本机样例',
            ...(modelLabel ? {modelDetails:[{modelId:'local/model',enabled:true,settings:{displayName:modelLabel}}]} : {}) }];
          if (command === 'retry_runtime' && pendingImage) {
            if (args.projectId !== projectId || args.chatArea !== chatArea || args.generation !== target.generation) throw 'STALE';
            pendingImage = undefined; target.generation++; calls.push({command}); return state()[0];
          }
          if (command === 'retry_runtime' && pendingEdit && args.generation===target.generation) {
            confirmedEditor=pendingEdit.editor;pendingEdit=undefined;target.generation++;
            calls.push({command});return state()[0];
          }
          if (command === 'load_area') return { ...args, state: 'open', imageContext: contextGeneration, messages: args.chatArea === 'main' ? structuredClone(messages) : [], draft: { text: stable === 'draft' && args.chatArea === 'main' ? 'draft' : '', attachments: [] },
            queuePending: args.chatArea==='main' && !!(pendingEdit || pendingImage),
            queue: structuredClone(args.chatArea === 'main' ? { queueId, version:pendingImage?.version??pendingEdit?.version??version, paused:pendingImage ? null : paused,
              items:pendingImage?.items??pendingEdit?.items??items.map(i=>confirmedEditor && i.state==='editing'?{...i,editableHere:args.editorId===confirmedEditor}:i),
              ...(batchId ? {batch:batchSnapshot()} : {}) } : { queueId: 'parallel', version: 1, paused: null, items: [] }),
            policy: { reasoningEffort: 'auto', autoCompact: false, permissionMode: 'acceptEdits' }, selection: { normal: null, taskFlow: null, compaction: null } };
          const { events, ...safe } = args;
          calls.push({ command, ...structuredClone(safe) });
          if (command === 'list_task_history' || command === 'read_task_detail') {
            if (args.projectId !== projectId) throw 'WRONG_PROJECT';
            const history=Reflect.get(window,'fifo');
            if(command==='list_task_history') {
              const from = args.cursor ? Number(args.cursor) : 0;
              return {projectId,queryId:args.queryId,rows:Array.from({length:Math.min(10,21-from)},(_,i)=>({entryId:`entry-${from+i}`,title:`任务 ${from+i} · ${'long-title-'.repeat(9)}`,chatArea:i%2?'parallel':'main',conversation:'a42398c1',outcome:'succeeded',...(history.ended?.[from+i]?{endedReason:history.ended[from+i]}:{}),completedAtMs:1797392700000-from-i})),nextCursor:from<20?String(from+10):null};
            }
            const key=args.target.entryId??args.target.itemId;
            if(history.failQuery){history.failQuery=false;throw 'READ_FAILED';}
            if(history.hold===key) await new Promise(resolve=>{history.release=()=>resolve(true);});
            if(history.mode) return {projectId,queryId:args.queryId,target:args.target,state:history.mode,detail:null};
            return {projectId,queryId:args.queryId,target:args.target,state:'ready',detail:{original:`原文 ${key}`,attachments:['参考资料-'+ 'a'.repeat(80)+'.png'],replies:['步骤一','步骤二'],answer:history.noAnswer?'':history.code?'```ts\n'+ 'if (a < b) '.repeat(90)+'\n```':`结论 ${key}`,...(history.gap?{missingReplies:true}:{}),truncated:key==='entry-1'}};
          }
          if(command==='cancel_task_history') return;
          if (command === 'stop_execution') {
            if (!execution || args.execution.executionId !== execution.executionId || args.execution.generation !== generation) throw 'STALE_EXECUTION';
            return 'cancelled'; // The ordered terminal still arrives separately via finish().
          }
          if (command === 'watch_execution') {
            if (missed) {
              missed = false;
              messages.push({ id: `cli-reply-${execution.executionId}`, role: 'assistant', createdAt: Date.now(), committedItem:items[0].itemId,
                segments: [{ id: 'body', kind: 'text', text: '已保存的快速结果' }] });
              items.shift(); execution = undefined; version++; claim();
              throw 'STALE_EXECUTION';
            }
            // watch_execution replays the complete ordered journal on every reattach.
            channel = events;
            for (const packet of backlog) channel.onmessage(packet);
            return;
          }
          if (!Object.entries(target).every(([key, value]) => (args.input ?? args.target)[key] === value)) throw 'WRONG_TARGET';
          if (command === 'submit_execution') {
            const { text, draftRevision, submissionId } = args.input;
            // Model the native IPC decisions for these specific inputs, not a second command parser.
            if (text.startsWith('/compact ') && (execution || paused || items.length)) throw '本区有未结束的任务，输入已保留。';
            const kind = text === '/cost' ? 'written' : text === '/review' ? 'claimed' : 'saved';
            if (Reflect.get(window,'fifo').failSave) throw '磁盘空间不足，本次更改未保存。请释放空间后重试。';
            const itemId = crypto.randomUUID();
            if (Reflect.get(window,'fifo').withBatch && !items.length) {
              batchId = itemId; nextNumber = 1; terminal.length = 0;
            }
            items.push({ text, revision: 1, sequence: ++sequence, itemId, state: 'waiting', attachments: [],
              ...(batchId ? {number:nextNumber++} : {}) });
            claim();
            latest = { ...target, kind, version: ++version, draftRevision, submissionId, itemId, execution: items[0].itemId === itemId ? execution : null };
            if (lost) return new Promise(() => {});
            return latest;
          }
          if (command === 'lookup_submission') return latest.submissionId === args.submissionId ? latest : null;
          if (command !== 'change_queue') throw command;
          const c = args.change;
          if(pendingEdit)throw 'DURABILITY_UNCERTAIN';
          if(c.action==='begin' && Reflect.get(window,'fifo').pendingBegin){
            const item=items.find(i=>i.itemId===c.itemId && i.revision===c.revision);
            if(!item || !paused || execution || !c.editorId)throw 'STALE';
            pendingEdit={items:structuredClone(items),version,editor:c.editorId};
            item.state='editing';item.revision++;version++;
            const fifo=Reflect.get(window,'fifo');
            if(fifo.wrongRevision)item.revision++;
            if(fifo.otherEditor)pendingEdit.editor=crypto.randomUUID();
            if(fifo.delayBeginError)await new Promise<void>(resolve=>{fifo.finishBegin=resolve;});
            throw 'DURABILITY_UNCERTAIN';
          }
          if(c.action==='detach' && Reflect.get(window,'fifo').failDetach){
            Reflect.get(window,'fifo').failDetach=false;
            throw 'IO';
          }
          if(confirmedEditor && (c.action==='cancel'||c.action==='save') && c.editorId!==confirmedEditor)throw 'WRONG_EDITOR';
          if (c.version !== undefined && c.version !== version) throw 'STALE';
          // The next task came from a phone, so the answer takes as long as the test wants.
          if (c.action === 'resume') await Reflect.get(window,'fifo').phone?.();
          if (c.action === 'pause') paused = 'manual';
          else if (c.action === 'resume') paused = null;
          else if (c.action === 'forceContinue' && items[0]?.state === 'unknown' && c.executionId === items[0].executionId &&
              c.itemId === items[0].itemId && c.revision === items[0].revision) {
            const prompts: Record<string,string> = {
              'zh-cn':'继续', 'zh-tw':'繼續', en:'Continue', ja:'続けてください', ko:'계속해 주세요', fr:'Continuez', de:'Bitte fortfahren',
            };
            if (!Object.hasOwn(prompts,c.language) || 'text' in c || 'attachments' in c) throw 'INVALID_FOLLOW_UP';
            items.shift(); paused = null;
            items.unshift({text:prompts[c.language], revision:1, sequence:++sequence, itemId:crypto.randomUUID(), state:'waiting', attachments:[]});
          }
          else if (c.action === 'review' && c.executionId === items[0]?.executionId) { items.shift(); paused = c.keepPaused ? 'manual' : null; }
          else if (c.action === 'detach') { paused = 'manual'; for (const i of items) if (i.state === 'editing') { i.state = 'waiting'; i.revision++; } }
          else {
            const item = items.find(i => i.itemId === c.itemId && i.revision === c.revision);
            if (!item || rejectEdit) { rejectEdit = false; throw 'STALE'; }
            if (c.action === 'remove') items.splice(items.indexOf(item), 1);
            else {
              item.state = c.action === 'begin' ? 'editing' : 'waiting';
              if (c.action === 'save') item.text = c.text;
              item.revision++;
            }
          }
          version++; claim();
        },
      },
    });
  }, {stable, ...options});
  await page.emulateMedia({ colorScheme: 'dark' });
  await page.setViewportSize({ width: 1120, height: 780 });
  await page.goto('/'); await page.locator('[data-area=main]').click();
  const chat = page.frameLocator('iframe');
  const input = chat.locator('[data-role=composer]'), queue = chat.locator('[data-role=task-queue]');
  const action = (key: string) => queue.locator(`[data-queue-action=${key}]`);
  const calls = () => page.evaluate(() => Reflect.get(window, 'fifo').calls as any[]);
  const finish = (outcome: string) => page.evaluate(result => Reflect.get(window, 'fifo').finish(result), outcome);
  /** Use the keyboard even while the prior execution is active. It must not activate Stop. */
  async function send(text: string) {
    await input.fill(text); await input.press('Enter');
    await expect(input).toHaveValue(''); await expect(queue).toContainText(text);
  }
  await expect(chat.locator('[data-cli-input]')).toBeVisible();
  await expect(chat.locator('[data-role=send]')).toBeVisible();
  return { errors, input, queue, chat, action, calls, send, finish };
}
