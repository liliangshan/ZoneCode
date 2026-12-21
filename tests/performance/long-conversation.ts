/** From the repository root: node --experimental-strip-types tests/performance/long-conversation.ts
 * Offline, sequential, independent from verify. No speed threshold or production IPC. */
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { mkdir, mkdtemp, readFile, writeFile } from 'node:fs/promises';
import { join, relative } from 'node:path';
import { release } from 'node:os';
import { chromium, webkit, expect, type Browser } from '@playwright/test';
import { build, preview, version as vite, createLogger } from 'vite';
import { desktop } from '../browser/executionDesktop.ts';
import { instrument, workload } from './measure.ts';

const root = join(import.meta.dirname,'../..');
const runs = 5, baseURL = 'http://127.0.0.1:1457';
const percentiles = (values:number[]) => {
  assert(values.length && values.every(v=>Number.isFinite(v) && v>=0));
  const arr = [...values].sort((a,b)=>a-b);
  const n = arr.length;
  return {n, median:(arr[Math.floor((n-1)/2)]!+arr[Math.floor(n/2)]!)/2, p95:arr[Math.ceil(n*.95)-1]!};
};
let stage = 'init';
async function sample(browser:Browser) {
  const context = await browser.newContext({baseURL,locale:'zh-CN',serviceWorkers:'block',acceptDownloads:false,
    deviceScaleFactor:1,viewport:workload.viewport,colorScheme:workload.theme});
  let blocked = 0;
  try {
    await context.route('**/*',route=>{
      if (new URL(route.request().url()).origin === baseURL) return route.continue();
      blocked++; return route.abort();
    });
    await context.routeWebSocket('**/*',socket=>{blocked++;void socket.close();});
    const page = await context.newPage();
    page.setDefaultTimeout(20000);
    await page.addInitScript(instrument,workload);
    const measure = (name:string,back=false) => {
      stage = name;
      return page.evaluate(([op,back])=>Reflect.get(window,'measure')[op](back),[name,back] as const);
    };
    stage = 'open';
    const {input,chat,submit,errors} = await desktop(page,workload.language);
    await measure('cold');
    stage = 'submit';
    await submit();
    await input.fill('draft-35');
    const scrollFrames:number[] = await measure('scroll');
    const stream:{frames:number[];patches:number[];intervals:number[]} = await measure('stream');
    await measure('selection');
    await measure('terminal');
    for(const target of ['parallel','main']) {
      stage = target;
      await page.locator(`[data-area=${target}]`).click();
      await measure('switched',target==='main');
    }
    stage = 'disclosure';
    const last = chat.locator('[data-role=assistant]').last();
    const toggle = last.locator('.task-process__toggle');
    await toggle.hover(); await toggle.press('Space');
    await expect(last.locator('.task-process__body')).toBeVisible();
    await toggle.press('Enter');
    await expect(toggle).toHaveAttribute('aria-expanded','false');
    await expect(toggle).toBeFocused();
    const metrics = await measure('result');
    assert.equal(blocked,0); assert.equal(errors.length,0);
    return {...metrics,blocked,errors:errors.length,scrollFrames,...stream,frameMs:percentiles(stream.frames),
      patchMs:percentiles(stream.patches),scrollFrameMs:percentiles(scrollFrames),actualTickMs:percentiles(stream.intervals)};
  } finally {await context.close();}
}

function summarize(samples:Awaited<ReturnType<typeof sample>>[]) {
  assert.equal(samples.length,runs);
  const durations = Object.fromEntries(Object.keys(samples[0].snapshots).map(name=>[name,percentiles(samples.map(s=>s.snapshots[name].ms))]));
  return {durations,openMs:percentiles(samples.map(s=>s.openMs)),frameMs:percentiles(samples.flatMap(s=>s.frames)),
    patchMs:percentiles(samples.flatMap(s=>s.patches)),actualTickMs:percentiles(samples.flatMap(s=>s.intervals)),
    scrollFrameMs:percentiles(samples.flatMap(s=>s.scrollFrames))};
}

async function run() {
  process.chdir(root);
  const parent = 'tests/.data/project-evaluation';
  await mkdir(parent,{recursive:true});
  const dir = await mkdtemp(join(parent,'z35-'));
  const temp = join(process.cwd(),dir);
  Object.assign(process.env,{TMPDIR:temp,TMP:temp,TEMP:temp,npm_config_offline:'true',CARGO_NET_OFFLINE:'true',RUSTUP_AUTO_INSTALL:'0'});
  const save = (file:string,data:unknown)=>writeFile(join(temp,file),JSON.stringify(data,null,2)+'\n',{flag:'wx'});
  console.log('Z35',relative(process.cwd(),temp));
  const logger = createLogger('silent');
  let warnings = 0, chunkWarnings = 0;
  logger.warn = message => {warnings++; if (message.includes('chunks are larger')) chunkWarnings++;};
  const options = {envDir:false,configLoader:'native',cacheDir:join(temp,'cache'),customLogger:logger,
    build:{outDir:join(temp,'dist')},preview:{host:'127.0.0.1',port:1457,strictPort:true,open:false}} as const;
  stage = 'build';
  await build(options);
  const lock = JSON.parse(await readFile('package-lock.json','utf8'));
  await save('method.json',{workload,runs,warmups:1,platform:process.platform,arch:process.arch,release:release(),
    node:process.version,vite,playwright:lock.packages['node_modules/playwright'].version,warnings,chunkWarnings,
    measurement:'ms; median and nearest-rank P95. Each fresh context: 200 history pairs + one live pair. Cold from navigation (includes automation), open/away/back from area click to stable DOM on two RAFs; away is an empty parallel view. Same shell on return, routing disables HTTP cache.',
    stream:'Top-window RAF callback intervals through two drain frames; patch = synchronous renderer.receive only. Scroll uses one write per RAF. Terminal includes simulated readback. Warm-up excluded from pooled frames.',
    memory:'iframe element count, top performance.memory.usedJSHeapSize in bytes (approximate, no forced GC); top PerformanceObserver longtask by start time within each phase; null = unavailable.',
    fingerprint:createHash('sha256').update(await readFile(join(temp,'dist/index.html'))).update(await readFile(join(temp,'dist/chat/main.js'))).digest('hex')});
  stage = 'preview';
  const server = await preview(options);
  let lostPositions = 0;
  try {
    for(const engine of [chromium,webkit]) {
      const name = engine.name();
      stage = 'launch-'+name;
      const browser = await engine.launch({headless:true,args:engine===chromium?['--enable-precise-memory-info']:[],
        env:{PATH:process.env.PATH ?? '',HOME:temp,TMPDIR:temp,TMP:temp,TEMP:temp}});
      try {
        const samples = [];
        for(let i=0;i<=runs;i++) {
          const row = await sample(browser);
          await save(`${name}-${i||'warmup'}.json`,row);
          if (!(Math.abs(row.restoredDelta) <= 1)) lostPositions++;
          if(i) samples.push(row);
          console.log(name,i?'sample':'warmup',i,row.frameMs.n);
        }
        const summary = {engine:name,version:browser.version(),...summarize(samples)};
        await save(`${name}-summary.json`,summary);
        console.log(name,JSON.stringify(summary));
      } finally {await browser.close();}
    }
  } finally {await server.close();}
  stage = 'restore';
  await save('verdict.json',{measured:2*runs,warmups:2,lostPositions});
  assert.equal(lostPositions,0,'Z35-reading-position');
}

run().catch(error=>{
  // Neither assertion text nor Playwright call logs belong in the evidence.
  const reason = String(error?.message).match(/Z35-[a-z-]+/)?.[0] ?? 'unavailable-or-assertion';
  console.error('Z35 incomplete',stage,reason);
  process.exitCode = 1;
});
