/** Browser-side part of the Z35 benchmark. Serialized by Playwright, no module closures. */
export const workload = {
  seed: 350019, turns: 200, userChars: 4, progressChars: 512, finalChars: 128,
  tools: 2, deltaChars: 8, intervalMs: 16, scrollFrames: 24,
  language: 'zh-cn', theme: 'dark', viewport: {width: 1120, height: 740}, chatWidth: 570,
} as const;

// Like execution-process.spec.ts, observe the real renderer, never send directly to it.
export function instrument(config: typeof workload) {
  if (window !== top) {
    Object.defineProperty(window, 'startChat', {configurable:true, set(start) {
      Object.defineProperty(window, 'startChat', {value:(...args:unknown[]) => {
        const renderer = start(...args), receive = renderer.receive;
        const patches: number[] = [];
        Reflect.set(window, 'patches', patches);
        renderer.receive = (message: {type:string}) => {
          if (message.type !== 'message/patch') return receive(message);
          const before = performance.now();
          const result = receive(message);
          patches.push(performance.now() - before);
          return result;
        };
        return renderer;
      }});
    }});
    return;
  }

  const tasks: {startTime:number;duration:number}[] = [];
  const observer = PerformanceObserver.supportedEntryTypes.includes('longtask') ? new PerformanceObserver(list => {
    tasks.push(...list.getEntries());
  }) : null;
  observer?.observe({type:'longtask', buffered:true});
  const now = () => performance.now();
  const frame = () => new Promise<void>(resolve => requestAnimationFrame(() => resolve()));
  const doc = () => document.querySelector('iframe')!.contentDocument!;
  const messages = () => doc().querySelector<HTMLElement>('[data-role=messages]')!;
  const input = () => doc().querySelector<HTMLTextAreaElement>('[data-role=composer]')!;
  const rows = (role:string) => messages().querySelectorAll(`[data-role=${role}]`);
  const last = () => rows('assistant')[rows('assistant').length - 1]!;
  const until = async (ready:()=>boolean) => {
    const start = now();
    do {
      await frame();
      if (ready()) { await frame(); if (ready()) return now(); }
    } while (now() - start < 20000);
    throw Error('not ready');
  };
  const check = (ok:boolean, code:string) => { if (!ok) throw Error('Z35-' + code); };
  const phases: Record<string,[number,number]> = {};
  const snapshots: Record<string,object> = {};
  function snapshot(name:string, start:number, end:number) {
    phases[name] = [start,end];
    const memory = Reflect.get(performance,'memory');
    snapshots[name] = {ms:end-start, elements:doc().getElementsByTagName('*').length,
      heapBytes:memory?.usedJSHeapSize ?? null, top:messages().scrollTop};
  }

  // Only the payload generator is seeded. The fixture and UI still issue their own opaque identities.
  let seed: number = config.seed;
  function text(size:number) {
    let value = '';
    for (let i=0;i<size;i++) {
      seed = (Math.imul(seed,1664525) + 1013904223) >>> 0;
      value += String.fromCharCode(97+(seed>>>16)%26);
    }
    return value;
  }
  const history: object[] = [];
  const replies: string[] = [];
  const toolId = (n:number) => n.toString(16).padStart(64,'0');
  function seedHistory(queueId:string) {
    for(let i=0;i<config.turns;i++) {
      const id = (n:number) => `00000000-0000-4000-8000-${String(n).padStart(12,'0')}`;
      const executionId = id(i+1), createdAt = 1700000000000 + 1000*i;
      const user = text(config.userChars), progress = text(config.progressChars), answer = text(config.finalChars);
      replies.push(answer);
      const tools = Array.from({length:config.tools},(_,j)=>({segment:j+1,callId:toolId(j+1),boundary:0,name:'Read',status:'success'}));
      history.push({id:`cli-user-${executionId}`,role:'user',createdAt,segments:[{id:'body',kind:'text',text:user}]},
        {id:`cli-reply-${executionId}`,role:'assistant',createdAt:createdAt+1,segments:[{id:'body',kind:'text',text:progress+answer}],
          requestTrace:{format:1,executionId,requests:[],spans:[{segment:0,text:progress},{segment:config.tools+1,text:answer}],
            task:{itemId:id(config.turns+i+1),queueId,anchorId:executionId,viewRevision:1999999,phase:'succeeded',elapsedMs:73000,tools},
            finalSegments:[config.tools+1]}});
    }
  }
  const queues: {version:number;items:number;pending:boolean}[] = [];
  let areaClick = 0;
  window.addEventListener('click', event => {
    if (event.target instanceof Element && event.target.closest('[data-area]')) areaClick = now();
  }, true);
  // desktop() selects main after navigation. Preserve its actual ordered Channel and load_area readback.
  window.addEventListener('DOMContentLoaded', () => {
    const ipc = Reflect.get(window,'__TAURI_INTERNALS__'), invoke = ipc.invoke;
    Object.assign(Reflect.get(window,'probe'), {structured:true,loss:true,misses:0});
    ipc.invoke = async (command:string,args:any) => {
      const result = await invoke(command,args);
      if (command !== 'load_area' || args.chatArea !== 'main') return result;
      if (!history.length) seedHistory(result.queue.queueId);
      const {version,items} = result.queue;
      queues.push({version,items:items.length,pending:!!result.queuePending});
      // The generic test fixture records one span per packet. Native Trace::saved instead
      // coalesces consecutive chunks of the same segment before projecting the readback.
      const trace = result.messages.at(-1)?.requestTrace;
      if (trace) {
        const spans: {segment:number;text:string}[] = [];
        for (const part of trace.spans) {
          const prev = spans.at(-1);
          if (prev && prev.segment === part.segment) prev.text += part.text;
          else spans.push(part);
        }
        trace.spans = spans;
        for (const tool of trace.task.tools) Object.assign(tool,{callId:toolId(tool.segment),boundary:0});
      }
      result.messages = [...structuredClone(history), ...result.messages];
      return result;
    };
  }, {once:true});

  let mount: Promise<void>, mounts = 0;
  const ready = () => !!doc().querySelector('[data-chat-view][data-cli-input]') && !input().readOnly && !input().disabled &&
    !!input().getClientRects().length && !!doc().querySelector('[data-role=send]')?.getClientRects().length;
  window.addEventListener('click',event => {
    if (!(event.target instanceof Element)) return;
    const destination = event.target.closest<HTMLElement>('[data-area]')?.dataset.area;
    if (!destination) return;
    const previous = document.querySelector('iframe')?.contentDocument;
    const phase = ++mounts === 1 ? 'cold' : destination === 'parallel' ? 'away' : 'back';
    const started = areaClick;
    mount = (async () => {
      const end = await until(() => {
        const current = document.querySelector('iframe')?.contentDocument;
        // An empty parallel template can be visible before startChat has actually mounted.
        if (!current || current === previous || !current.querySelector('[data-chat-view][data-desktop] [data-role=messages]') ||
            !Reflect.get(current.defaultView!, 'patches') || current.documentElement.lang !== config.language) return false;
        if (phase === 'away') return !!input()?.getClientRects().length && !rows('assistant').length;
        return ready() && rows('assistant').length === config.turns + Number(phase === 'back');
      });
      snapshot(phase,phase === 'cold' ? 0 : started,end);
      if (phase === 'cold') phases.open = [started,end];
    })();
  }, true);

  const probe = () => Reflect.get(window,'probe');
  const body = text(config.progressChars), answer = text(config.finalChars);
  let anchor = 0, restoredDelta = NaN;
  const checkDraft = (focus:boolean) => {
    const el = input();
    check(el.value === 'draft-35','draft-value');
    check(el.selectionStart === 1 && el.selectionEnd === 5,'draft-range');
    check(el.selectionDirection === 'backward','draft-direction');
    if (focus) {
      check(doc().activeElement === el,'focus');
      check(Math.abs(messages().scrollTop-anchor) <= 1,'reading-position');
    } else {
      // Report this presentation-only regression after sampling. Never continue past a draft or isolation failure.
      restoredDelta = messages().scrollTop - anchor;
    }
  };
  const checkFinal = () => {
    const message = last();
    check(rows('user').length === config.turns+1 && rows('assistant').length === config.turns+1,'turn-count');
    check(message.getAttribute('data-task-phase') === 'succeeded' && message.getAttribute('data-pending') === 'false','terminal');
    check(message.querySelectorAll('[data-final-part]').length === 1 && message.querySelector('[data-final-part]')?.textContent === answer,'final-answer');
    check(message.querySelectorAll('[data-tool-status=success]').length === config.tools,'tools');
    check(message.querySelectorAll('.task-process__body [data-task-segment]').length === config.tools+1 &&
      message.querySelector('.task-process__body [data-task-segment]')?.textContent === body,'progress-replay');
    check(message.querySelector('.task-process__toggle')?.getAttribute('aria-expanded') === 'false' &&
      !!message.querySelector('.task-process__body[hidden]'),'collapsed');
  };
  Reflect.set(window,'measure',{
    async cold() {
      await mount;
      const root = doc().documentElement;
      check(root.lang === config.language && root.dataset.theme === config.theme && innerWidth === config.viewport.width &&
        innerHeight === config.viewport.height && doc().querySelector('[data-chat-view]')?.clientWidth === config.chatWidth,'layout');
      const answers = messages().querySelectorAll('[data-final-part]');
      check(mounts === 1 && ready() && rows('user').length === config.turns && answers.length === config.turns &&
        [...answers].every((node,i)=>node.textContent === replies[i]),'history');
      check(messages().querySelectorAll('[data-tool-status=success]').length === config.tools*config.turns,'history-tools');
      check(Math.abs(messages().scrollHeight - messages().clientHeight - messages().scrollTop) <= 1,'initial-bottom');
      check(probe().calls.length === 0 && probe().version() === 1,'initial-actions');
    },
    async scroll() {
      const el = input();
      el.setSelectionRange(1,5,'backward');
      const list = messages();
      await frame();
      const initial = list.scrollTop;
      const gaps = [];
      const start = now();
      let prev = start;
      for(let i=1;i<=config.scrollFrames;i++) {
        list.scrollTop = Math.round(initial*(1-i/(2*config.scrollFrames)));
        await frame();
        const time = now(); gaps.push(time-prev); prev=time;
      }
      anchor = list.scrollTop;
      check(anchor > list.clientHeight && Math.abs(initial/2-anchor) <= 1,'scroll');
      checkDraft(true);
      snapshot('scroll',start,prev);
      return gaps;
    },
    async stream() {
      const p = probe(), patches:number[] = Reflect.get(doc().defaultView!, 'patches');
      const loads = p.loads;
      check(p.version() === 2 && p.calls.length === 2,'running-actions');
      const frames:number[] = [], intervals:number[] = [];
      await frame();
      patches.length = 0;
      const start = now();
      let prior = start, tick = start;
      let raf = 0;
      function sample() {
        const t = now(); frames.push(t-prior); prior=t;
        raf = requestAnimationFrame(sample);
      }
      raf = requestAnimationFrame(sample);
      const count = config.progressChars/config.deltaChars;
      await new Promise<void>(resolve => {
        let i=0;
        const timer = setInterval(() => {
          const time = now(); intervals.push(time-tick); tick=time;
          const pos = i*config.deltaChars;
          p.push({type:'text',segment:0,delta:body.slice(pos,pos+config.deltaChars)});
          if (++i%(count/config.tools) === 0) {
            const segment = i/(count/config.tools), id = `t${segment}`;
            p.push({type:'tool',id,segment,name:'Read'});
            p.push({type:'toolResult',id,segment,failed:false,content:'ok'});
          }
          if (i === count) { clearInterval(timer); resolve(); }
        },config.intervalMs);
      });
      await frame(); await frame(); cancelAnimationFrame(raf);
      snapshot('stream',start,prior);
      check(frames.length > 0 && patches.length > 0 && intervals.length === count && patches.length <= count,'timing');
      check(last().textContent?.includes(body) === true && last().querySelectorAll('[data-tool-status=success]').length === config.tools,'live-content');
      check(p.loads === loads && p.version() === 2 && p.calls.length === 2,'stream-actions');
      checkDraft(true);
      return {frames,intervals,patches:patches.slice()};
    },
    async selection() {
      // A document Range while a textarea is still active clears its native selection in both engines.
      // Exercise reading and editing separately without rewriting the draft or restoring a range ourselves.
      input().blur();
      const range = doc().createRange(), selection = doc().getSelection()!;
      const line = messages().querySelectorAll('[data-final-part]')[config.turns/2]!;
      const node = line.querySelector('p')!.firstChild!;
      range.setStart(node,0); range.setEnd(node,16);
      selection.removeAllRanges(); selection.addRange(range);
      const expected = replies[config.turns/2]!.slice(0,16);
      check(selection.toString() === expected,'initial-selection');
      probe().push({type:'text',segment:config.tools+1,delta:answer});
      await frame(); await frame();
      check(selection.toString() === expected && line.isConnected,'text-selection');
      check(last().textContent?.includes(answer) === true,'answer-patch');
      selection.removeAllRanges();
      input().focus({preventScroll:true});
      checkDraft(true);
    },
    async terminal() {
      const p = probe(), loads = p.loads;
      const start = now();
      p.push({type:'finalParts',segments:[config.tools+1]});
      p.push({type:'taskState',phase:'succeeded',elapsedMs:73000});
      p.push({type:'terminal',outcome:'succeeded'});
      const end = await until(()=>p.loads>loads && ready() && !!last().querySelector('[data-final-part]') && !doc().querySelector('[data-queue-action=stop]'));
      snapshot('terminal',start,end);
      checkFinal(); checkDraft(true);
      check(p.version() === 3 && queues.at(-1)?.items === 0 && queues.at(-1)?.version === 3,'terminal-queue');
    },
    async switched(back:boolean) {
      await mount;
      if (back) {checkFinal(); checkDraft(false);}
      else {
        check(!!Reflect.get(doc().defaultView!, 'patches') && doc().documentElement.lang === config.language &&
          !!doc().querySelector('[data-chat-view][data-desktop]'),'parallel-mount');
        check(input().value === '' && rows('user').length === 0 && rows('assistant').length === 0,'isolated');
      }
    },
    async result() {
      await frame();
      const p = probe(), actions = p.calls.map((c:{command:string})=>c.command);
      check(mounts === 3 && actions.join(',') === 'submit_execution,watch_execution' && p.version() === 3,'subscriptions');
      check(queues.every(q=>!q.pending) && [1,2,3].every(v=>queues.some(q=>q.version === v && q.items === Number(v===2))),'queue-snapshots');
      tasks.push(...(observer?.takeRecords() ?? [])); observer?.disconnect();
      const longTasks = observer ? Object.fromEntries(Object.entries(phases).filter(([k])=>k!=='open').map(([name,[start,end]])=>{
        const spans = tasks.filter(t=>t.startTime>=start && t.startTime<end).map(t=>t.duration);
        return [name,spans];
      })) : null;
      return {snapshots,openMs:phases.open![1]-phases.open![0],longTasks,queues,mounts,loads:p.loads,restoredDelta,
        submits:actions.filter((a:string)=>a==='submit_execution').length,watches:actions.filter((a:string)=>a==='watch_execution').length};
    },
  });
}
