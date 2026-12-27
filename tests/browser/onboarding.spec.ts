import { expect, test, type Locator, type Page } from '@playwright/test';
import type { Region, Setup } from '../../src/bridge/storage';
import type { Defaults } from '../../src/settings/WorkspaceModels';
import type { NativePreferences, Provider } from '../../src/settings/preferences';

const packages = [
  { component: 'cli', version: '2.1.352', bytes: 332306800, source: 'storage.googleapis.com' },
  { component: 'node', version: '22.22.0', bytes: 49923798, source: 'nodejs.org' },
  { component: 'npx', version: '10.9.4', bytes: 2714849, source: 'registry.npmjs.org' },
  { component: 'chromium', version: '149.0.7827.55', bytes: 179277110, source: 'storage.googleapis.com' },
] as const;
type Kind = typeof packages[number]['component'];
type Request = { region?: Region; token?: string; attempt?: string; preferences?: NativePreferences; provider?: Provider;
  decision?: string; defaults?: Defaults; component?: Kind };
type Scenario = 'fresh' | 'browserOnly' | 'installed' | 'repair' | 'offline' | 'cancel' | 'late' | 'narrow' | 'stale' | 'invalid' | 'unknown' | 'disabled';
const offline = '下载失败。请检查网络后重试，已选配置已保留。';

/** Only the native boundary is simulated. Exercise the actual provider editor and wizard. */
async function desktop(page: Page, scenario: Scenario, vault?: 'locked' | 'recoveryRequired' | 'ready') {
  const narrow = scenario === 'narrow';
  const setup: Setup = { finished: false, repair: scenario === 'repair' };
  const installed = new Set<Kind>(['installed','stale','disabled'].includes(scenario) ? ['cli','node','npx','chromium'] :
    scenario === 'repair' ? ['cli','npx','chromium'] : scenario === 'browserOnly' ? ['cli','node','npx'] : []);
  const calls: { cmd: string; args: Request }[] = [], errors: string[] = [], batches: Kind[][] = [];
  const projectId = crypto.randomUUID();
  let revision = crypto.randomUUID(), defaultContextLength = 512000;
  const provider: Provider = {id: crypto.randomUUID(), name:narrow ? 'Standort'.repeat(15) : '示例服务', revision, enabled:true,
    models:['chat', 'flow', 'compact', 'image'], protocol:scenario==='installed' ? 'anthropic' : 'openai-compatible', baseUrl:'https://fixture.invalid/v1'};
  const providers: Provider[] = ['installed','stale','narrow','repair'].includes(scenario) ? [provider] :
    scenario === 'disabled' ? [{...provider, enabled:false}] : [];
  let language: NativePreferences['language'] = narrow ? 'de' : null;
  let token = '', failed = false, saved: Defaults | undefined;
  let pending: { attempt: string; finish: () => void } | undefined;
  function inspect() {
    token = crypto.randomUUID();
    const rows = packages.map(p=>({ ...p,
      ...(setup.region==='china' ? {source:'cdn.npmmirror.com', bytes:p.component==='cli'?157098622:p.bytes}:{}),
      installed:installed.has(p.component), ready:installed.has(p.component) && (p.component!=='npx' || installed.has('node')) }));
    return {token,region:setup.region,tools:rows.slice(0,3),chromium:rows[3],coreVersion:'1.61.1'};
  }
  page.on('pageerror', e=>errors.push(e.message));
  page.on('request',req=>{if (/^https?:/.test(req.url()) && new URL(req.url()).hostname!=='127.0.0.1') errors.push('external request');});
  await page.exposeFunction('setupIPC',(cmd:string,args:Request={})=>{
    calls.push({cmd,args});
    switch(cmd) {
      case 'load_preferences': return { language, theme:narrow?'light':'dark', size:'normal', uiFont:'system', chatFont:'inherit' };
      case 'save_preferences': language=args.preferences!.language; return;
      case 'list_projects': return {setup,projects:[],vault};
      case 'credential_vault':
        if (vault === 'locked' && Reflect.get(args,'retry')) vault = 'ready';
        return vault;
      case 'inspect_environment':
        if (vault && vault !== 'ready') throw '凭据库已锁定';
        if (!args.region || Object.keys(args).length!==1) throw new Error('invalid inspection');
        setup.region=args.region;
        if(scenario==='invalid' && !failed){ failed=true;return {region:args.region,token:'old',coreVersion:'1.61.1',tools:inspect().tools}; }
        return inspect();
      case 'cancel_setup_download':
        if(!pending || pending.attempt!==args.attempt)return false;
        pending.finish();pending=undefined;return scenario==='cancel';
      case 'download_setup': {
        if(args.component || !args.attempt || args.token!==token || args.region!==setup.region || installed.size===4) {
          errors.push('unexpected download');throw '设置已变化，请重新检测。';
        }
        const missing=packages.map(p=>p.component).filter(k=>!installed.has(k)); batches.push(missing);
        const finish=()=>{ for(const kind of missing) installed.add(kind);return inspect(); };
        if(!failed && scenario==='offline'){ failed=true;installed.add('node');throw offline; }
        if(!failed && (scenario==='cancel'||scenario==='late')){
          failed=true;
          return new Promise((resolve,reject)=>{pending={attempt:args.attempt!,finish:()=>{
            if(scenario==='cancel'){installed.add('cli');reject('SETUP_CANCELLED');}else resolve(finish());
          }};});
        }
        return finish();
      }
      case 'fetch_provider_models': return ['chat','flow','compact'];
      case 'list_providers': return { providers, revision, defaultContextLength };
      case 'preview_context': return { token:revision, retired:0, rows:providers.flatMap(p => p.models.map(model => ({provider:p.name,model,length:defaultContextLength,disabled:false,uses:[],maxTokens:0}))) };
      case 'set_default_context': {
        const length = Reflect.get(args, 'contextLength');
        if (Reflect.get(args,'revision') !== revision || !Number.isInteger(length) || length <= 0) throw new Error('invalid context edit');
        defaultContextLength = length;
        revision = crypto.randomUUID();
        for (const row of providers) row.revision = revision;
        return { providers, revision, defaultContextLength };
      }
      case 'add_provider': providers.push({...args.provider!,enabled:true,revision}); return providers;
      case 'workspace_defaults':
        if(installed.size!==4 || args.token!==token || !providers.some(p=>p.enabled && p.models.length))throw new Error('invalid defaults request');
        return saved ?? {revision, choices:{normal:null,taskFlow:null,compaction:null},image:null,
          policy:{reasoningEffort:'auto',permissionMode:scenario==='installed'?'acceptEdits':'bypassPermissions',autoCompact:false}};
      case 'finish_setup':
        if(args.decision!=='start'||args.token!==token||installed.size!==4||!args.defaults?.choices.normal||args.defaults.revision!==revision){
          errors.push('premature finish'); throw new Error('invalid finish');
        }
        if(scenario==='stale'&&!failed){failed=true;installed.delete('npx');throw '设置已变化，请重新检测。';}
        saved=args.defaults;setup.finished=true;setup.repair=false;return [];
      case 'choose_workspace':
        if(!setup.finished)throw new Error('premature project open');
        return {projectId,displayName:'网站改版',path:'/workspace/site',state:'open'};
      case 'load_area': return {...args,state:'open',messages:[],draft:{text:'保留的草稿',attachments:[]},queue:{queueId:'own',version:2,items:[],paused:'manual'}};
      default: errors.push(cmd);throw new Error('unexpected IPC');
    }
  });
  await page.addInitScript((unknown:boolean)=>{
    if(unknown) {
      Object.defineProperty(navigator,'languages',{get(){throw new Error('locale unavailable');}});
      Object.defineProperty(navigator,'language',{get(){return undefined;}});
    }
    if (window === top) {
      const call = Reflect.get(window, 'setupIPC');
      Object.assign(window, {isTauri:true,__TAURI_INTERNALS__:{
        transformCallback: () => 1, unregisterCallback: () => {},
        invoke(cmd: string, args: Request & { progress?: {onmessage: (event: unknown) => void} } = {}) {
          const {progress, ...rest} = args;
          if (cmd === 'download_setup') {
            if (!progress) throw new Error('missing progress channel');
            Reflect.set(window, 'downloadProgress', progress.onmessage);
          }
          return call(cmd, rest);
        },
      }});
    }
  },scenario==='unknown');
  const viewport=narrow ? {width:320,height:710} : {width:1040,height:715};
  await page.setViewportSize(viewport);await page.goto('/');
  const dialog=page.locator('.onboarding'), primary=dialog.locator('.setup-actions .filled');
  const row=(kind:Kind)=>dialog.locator(`[data-component=${kind}]`);
  const requests=(name:string)=>calls.filter(c=>c.cmd===name).map(c=>c.args);
  await expect(dialog).toBeVisible();await expect(dialog.locator('.small-status')).toHaveText('1 / 4');
  expect(await dialog.boundingBox()).toEqual({x:0,y:0,...viewport});
  expect(requests('inspect_environment')).toEqual([]);expect(requests('download_setup')).toEqual([]);
  return {dialog,primary,setup,requests,errors,batches,row,language:dialog.locator('#setup-language'),region:dialog.locator('#setup-region'),
    back:dialog.locator('.setup-actions button').first(),saved:()=>saved};
}

async function pick(trigger: Locator, value: string | number) {
  await trigger.click();
  const list = trigger.page().getByRole('listbox');
  const option = typeof value === 'number' ? list.getByRole('option').nth(value) : list.locator(`[data-value="${value}"]`);
  await option.click();
  await expect(list).toHaveCount(0);
}

for (const state of ['locked','recoveryRequired'] as const) {
  test(`runtime vault: ${state} must not trigger a tool download or an implicit unlock`,async({page},info)=>{
    const {dialog,primary,requests,batches,errors}=await desktop(page, state==='locked'?'installed':'narrow',state);
    const notice=dialog.locator('.vault-notice');
    await expect(notice).toBeVisible();await expect(primary).toBeDisabled();
    const retry=notice.locator('button');
    if(state==='locked')await retry.hover();
    for(const width of [760,320]) {
      await page.setViewportSize({width,height:720});
      expect(await notice.evaluate(el=>el.scrollWidth-el.clientWidth)).toBeLessThanOrEqual(1);
      await dialog.locator('.setup-body').screenshot({path:info.outputPath(`${state}-${width}.png`)});
    }
    const attempts=()=>requests('credential_vault').filter(r=>Reflect.get(r,'retry'));
    expect(attempts()).toHaveLength(0);
    if(state==='locked') {
      await retry.click();await expect(notice).toHaveCount(0);await expect(primary).toBeEnabled();
      expect(attempts()).toHaveLength(1);expect(requests('inspect_environment')).toHaveLength(0);
      await primary.click();await expect(dialog.locator('[data-ready=true]')).toHaveCount(4);
      expect(attempts()).toHaveLength(1);
    } else {
      await expect(retry).toHaveCount(0);expect(requests('inspect_environment')).toHaveLength(0);
    }
    expect(batches).toEqual([]);expect(errors).toEqual([]);
  });
}

test('four screens: language, one installation, provider gate, workspace roles and switches',async({page},info)=>{
  const {dialog,primary,region,language,setup,requests,batches,errors,saved}=await desktop(page,'fresh');
  await page.keyboard.press('Escape'); await expect(dialog).toBeVisible();
  await expect(language).toHaveAttribute('value','auto');await expect(region).toHaveAttribute('value','china');
  await region.hover();await page.screenshot({path:info.outputPath('language.png')});
  await primary.click(); await expect(primary).toHaveText('下载安装');
  await expect(dialog.locator('[data-component]')).toHaveCount(4);
  await expect(dialog.locator('.setup-components button')).toHaveCount(0);
  await expect(dialog).toContainText('Playwright Core 1.61.1');
  await expect(dialog).toContainText('Chromium · 149.0.7827.55');
  await expect(dialog).toContainText('389.0 MB');
  await expect(dialog).toContainText('157.1 MB');await expect(dialog).toContainText('npmmirror');
  await expect(dialog).not.toContainText(/跳过|稍后再说|选择已有 CLI/);
  await page.keyboard.press('Escape');await page.mouse.click(2,2);await expect(dialog).toBeVisible();
  expect(batches).toEqual([]);await primary.hover();await page.screenshot({path:info.outputPath('tools.png')});
  await primary.click(); await expect(dialog.locator('[data-ready=true]')).toHaveCount(4);
  await expect(primary).toHaveText('下一步');expect(batches).toEqual([['cli','node','npx','chromium']]);
  expect(requests('list_providers')).toEqual([]);expect(setup.finished).toBe(false);
  await primary.click();await expect(dialog).toHaveAttribute('data-step','3');await expect(primary).toBeDisabled();
  await dialog.locator('[data-launch=first]').click(); await expect(primary).toHaveCount(0);
  await dialog.locator('[name=name]').fill('Example');
  const protocol = dialog.getByRole('combobox',{name:'协议'});
  await protocol.click(); await page.keyboard.press('Escape'); await expect(protocol).toBeFocused();
  await expect(dialog.locator('[name=name]')).toHaveValue('Example');
  await pick(protocol,'openai-compatible');
  await dialog.locator('[name=baseUrl]').fill('https://fixture.invalid/v1');
  await dialog.getByRole('button',{name:'自动拉取'}).click();
  await dialog.getByRole('button',{name:'全选结果'}).click();
  await expect(dialog.locator('.model-chip')).toHaveText(['chat','flow','compact']);
  await dialog.locator('[name=modelId]').fill('image');
  await dialog.locator('[name=modelId]').press('Enter');
  await expect(dialog.locator('.model-chip')).toHaveText(['chat','flow','compact','image']);
  expect(requests('fetch_provider_models')).toHaveLength(1);
  expect(requests('add_provider')).toHaveLength(0);
  await page.screenshot({path:info.outputPath('editor.png')});
  await dialog.locator('button[type=submit]').click();await expect(primary).toBeEnabled();
  await expect(dialog.locator('.provider-list')).toContainText('Example');await page.screenshot({path:info.outputPath('providers.png')});
  await primary.click();await expect(dialog).toHaveAttribute('data-step','4');
  await expect(dialog.getByRole('combobox',{name:'普通模型'})).toHaveText('Example · chat');
  for(const [name,index] of [['taskFlow',2],['compaction',3],['image',4]] as const) await pick(dialog.locator(`[name=${name}]`),index);
  await pick(dialog.locator('[name=reasoningEffort]'),'high');
  const compact=dialog.getByRole('switch',{name:'自动压缩'});
  await expect(compact).not.toBeChecked(); await compact.click(); await expect(compact).toBeChecked();
  const access=dialog.locator('[name=permissionMode]');
  await expect(access).toHaveText('完全访问'); await access.click();
  const menu=dialog.locator('.lls-access-menu');
  await expect(menu.locator('strong')).toHaveText(['受限访问','完全访问']);
  await expect(menu.locator('[aria-pressed=true] strong')).toHaveText('完全访问');
  await expect(menu).toBeInViewport({ratio:1});
  await menu.locator('button').first().hover();
  await page.screenshot({path:info.outputPath('access.png')});
  await menu.locator('button').first().click(); await expect(access).toHaveText('受限访问');
  await access.press('ArrowDown'); await page.keyboard.press('End'); await page.keyboard.press('Enter');
  await expect(access).toHaveText('完全访问');
  await page.screenshot({path:info.outputPath('defaults.png')});
  expect(requests('finish_setup')).toEqual([]);await primary.click();await expect(dialog).toHaveCount(0);
  expect(saved()).toMatchObject({choices:{normal:{modelId:'chat'},taskFlow:{modelId:'flow'},compaction:{modelId:'compact'}},
    image:{modelId:'image'},policy:{reasoningEffort:'high',autoCompact:true,permissionMode:'bypassPermissions'}});
  expect(requests('choose_workspace')).toEqual([]);await page.reload();await expect(page.locator('.welcome .primary')).toBeVisible();
  await expect(dialog).toHaveCount(0);expect(errors).toEqual([]);
});

test('language changes suggest a region; manual override binds inspection and persists',async({page})=>{
  const {dialog,primary,region,language,requests,errors,back}=await desktop(page,'fresh');
  for(const value of ['zh-tw','ja','ko','de','fr','en','zh-cn']) {
    await pick(language,value);await expect(page.locator('html')).toHaveAttribute('lang',value);
    await expect(region).toHaveAttribute('value',value==='zh-cn'?'china':'international');
  }
  await pick(region,'international');await primary.click();await expect(dialog).toContainText('storage.googleapis.com');
  await expect(dialog).toContainText('564.2 MB');expect(requests('inspect_environment')).toEqual([{region:'international'}]);
  await page.reload();await expect(region).toHaveAttribute('value','international');await expect(language).toHaveAttribute('value','zh-cn');
  await pick(language,'auto');await expect(region).toHaveAttribute('value','china');await primary.click();
  await expect(dialog).toContainText('cdn.npmmirror.com'); await back.click();await expect(dialog).toHaveAttribute('data-step','1');
  expect(requests('save_preferences').at(-1)?.preferences?.language).toBeNull();expect(errors).toEqual([]);
});

test('custom dropdown: hover, keyboard, focus, dismissal and viewport edges', async ({page}, info) => {
  const {dialog, language, region, requests, errors} = await desktop(page,'fresh');
  const list = dialog.getByRole('listbox');
  await language.click();
  await expect(list.getByRole('option')).toHaveCount(8);
  await expect(list.getByRole('option',{selected:true})).toContainText('跟随系统');
  await list.getByRole('option',{name:'简体中文',exact:true}).click();
  await language.click();
  await list.getByRole('option',{name:'English'}).hover();
  await expect(list.locator('[data-active]')).toHaveText('English');
  await expect(list.getByRole('option',{selected:true})).toHaveText('简体中文');
  await expect(list).toBeInViewport({ratio:1});
  const box = (await language.boundingBox())!, menu = (await list.boundingBox())!;
  expect(menu.width).toBeCloseTo(box.width,0); expect(menu.y).toBeGreaterThan(box.y+box.height);
  await page.screenshot({path:info.outputPath('language-open.png'),animations:'disabled'});
  await page.keyboard.press('Escape'); await expect(list).toHaveCount(0); await expect(language).toBeFocused();
  await language.press('Space'); await page.keyboard.press('End'); await expect(list.locator('[data-active]')).toHaveText('Deutsch');
  await page.keyboard.press('Home'); await page.keyboard.press('ArrowDown'); await page.keyboard.press('ArrowUp');
  await expect(list.locator('[data-active]')).toContainText('跟随系统');
  await page.keyboard.press('e'); await page.keyboard.press('Enter');
  await expect(language).toHaveText('English'); await expect(region).toHaveAttribute('value','international');
  await region.click(); await expect(list.getByRole('option')).toHaveCount(2);
  await page.screenshot({path:info.outputPath('region-open.png'),animations:'disabled'});
  await language.click(); await expect(list).toHaveCount(1); await expect(list.getByRole('option')).toHaveCount(8);
  await page.keyboard.press('Tab'); await expect(list).toHaveCount(0); await expect(region).toBeFocused();
  await region.click(); await dialog.locator('h2').click(); await expect(list).toHaveCount(0);
  await page.setViewportSize({width:320,height:395}); await language.click();
  await expect(list).toHaveAttribute('data-side','above'); await expect(list).toBeInViewport({ratio:1});
  await page.keyboard.press('End'); await expect(list.getByRole('option').last()).toBeInViewport({ratio:1});
  await page.screenshot({path:info.outputPath('opens-up.png'),animations:'disabled'});
  await page.keyboard.press('Escape'); await expect(dialog).toHaveAttribute('data-step','1');
  expect(requests('save_preferences')).toHaveLength(2); expect(requests('inspect_environment')).toEqual([]); expect(errors).toEqual([]);
});

test('unavailable system language falls back to English without overwriting preferences',async({page})=>{
  const {dialog,language,region,requests}=await desktop(page,'unknown');
  await expect(dialog.locator('h2')).toHaveText('Language and region');await expect(language).toHaveAttribute('value','auto');
  await expect(region).toHaveAttribute('value','international');expect(requests('save_preferences')).toEqual([]);
});

test('the three CLI tools alone never unlock setup; download only the full browser', async ({page},info)=>{
  const {dialog,primary,row,batches,requests,errors}=await desktop(page,'browserOnly');
  await primary.click();
  await expect(row('chromium')).toContainText('待安装');
  await expect(row('chromium')).toContainText('179.3 MB');
  await expect(primary).toHaveText('下载安装');
  await page.keyboard.press('Escape');await expect(dialog).toHaveAttribute('data-step','2');
  await primary.hover();await primary.click();
  expect(batches).toEqual([['chromium']]);
  await expect(row('chromium')).toContainText('已就绪');
  await expect(primary).toHaveText('下一步');
  await page.screenshot({path:info.outputPath('browser-ready.png')});
  expect(requests('finish_setup')).toEqual([]);expect(errors).toEqual([]);
});

for(const scenario of ['installed','repair','offline','invalid'] as const)test(`batch ${scenario}: reuse complete items, no automatic retry`,async({page})=>{
  const {dialog,primary,row,batches,requests,errors}=await desktop(page,scenario);await primary.click();
  if(scenario==='invalid'){
    await expect(dialog.getByRole('alert')).toHaveCount(1);await expect(primary).toBeDisabled();
    await dialog.locator('.recheck').click();
  }
  await expect(row('cli')).toBeVisible();
  if(scenario!=='installed') {
    if(scenario==='repair')await expect(row('npx')).toContainText('等待验证');
    await expect(primary).toHaveText('下载安装');await primary.click();
    if(scenario==='offline'){
      await expect(dialog.getByRole('alert')).toHaveText(offline);await expect(row('node')).toHaveAttribute('data-ready','true');
      expect(batches).toHaveLength(1);await primary.click();
    }
  }
  await expect(dialog.locator('[data-ready=true]')).toHaveCount(4);await expect(primary).toHaveText('下一步');
  expect(batches).toEqual(scenario==='installed'?[]:scenario==='repair'?[['node']]:scenario==='offline'?[['cli','node','npx','chromium'],['cli','npx','chromium']]:[['cli','node','npx','chromium']]);
  expect(requests('finish_setup')).toEqual([]);expect(errors).toEqual([]);
});

for(const scenario of ['cancel','late'] as const)test(`batch ${scenario}: cancellation never finishes setup`,async({page})=>{
  const {dialog,primary,batches,requests,errors}=await desktop(page,scenario);
  await primary.click();await expect(primary).toHaveText('下载安装');await primary.click();
  await expect(dialog.locator('progress')).toBeVisible();await page.keyboard.press('Escape');
  await dialog.getByRole('button',{name:'取消下载'}).click();
  if(scenario==='cancel'){
    await expect(dialog).toContainText('下载已取消');await expect(primary).toHaveText('下载安装');await primary.click();
    expect(batches).toEqual([['cli','node','npx','chromium'],['node','npx','chromium']]);
    const attempts=requests('download_setup');expect(attempts[0]?.attempt).not.toBe(attempts[1]?.attempt);
  }
  await expect(primary).toHaveText('下一步');await expect(dialog).toHaveAttribute('data-step','2');
  expect(requests('cancel_setup_download')).toEqual([{attempt:requests('download_setup')[0]?.attempt}]);
  expect(requests('finish_setup')).toEqual([]);expect(errors).toEqual([]);
});

test('global context: set a default before the first provider, then sync and finish setup', async ({page}, info) => {
  const {dialog,primary,requests,errors,back} = await desktop(page,'fresh');
  await primary.click(); await expect(primary).toHaveText('下载安装'); await primary.click(); await expect(primary).toHaveText('下一步'); await primary.click();
  const card = dialog.locator('.context-default'), popup = card.locator('dialog'), input = popup.locator('[name=defaultContextLength]');
  await expect(card).toContainText('512000 tokens'); await card.locator('[data-group=normal] button').hover();
  await page.screenshot({path:info.outputPath('setup-context.png')});
  await card.locator('[data-group=normal] button').click(); await expect(input).toBeFocused(); await expect(popup.locator('[value=all]')).toBeDisabled();
  await input.fill('256000'); await popup.locator('[type=submit]').click(); await expect(card).toContainText('256000 tokens');
  await dialog.locator('[data-launch=add]').click(); await dialog.locator('[name=name]').fill('示例服务');
  await dialog.locator('[name=modelId]').fill('first-model'); await dialog.locator('button[type=submit]').click();
  await expect(primary).toBeEnabled(); await card.locator('[data-group=normal] button').click(); await expect(input).toHaveValue('256000');
  await input.fill('128000'); await popup.locator('[value=all]').check(); await popup.locator('[type=submit]').click();
  await expect(card).toContainText('128000 tokens'); await primary.click(); await expect(dialog).toHaveAttribute('data-step','4');
  await back.click(); await expect(card).toContainText('128000 tokens'); await primary.click(); await expect(primary).toHaveText('完成配置'); await primary.click();
  await expect(dialog).toHaveCount(0); expect(requests('set_default_context')).toMatchObject([{contextLength:256000,syncExisting:false},{contextLength:128000,syncExisting:true}]);
  expect(requests('finish_setup')).toHaveLength(1); expect(errors).toEqual([]);
});

test('step three: manual setup only; back preserves provider and model choices', async ({page}, info) => {
  const {dialog,primary,requests,errors,back}=await desktop(page,'fresh');
  await primary.click();await expect(primary).toHaveText('下载安装');await primary.click();await expect(primary).toHaveText('下一步');await primary.click();
  await expect(dialog).toHaveAttribute('data-step','3');
  await expect(dialog.locator('.provider-heading button')).toHaveCount(1);
  await expect(dialog).not.toContainText(/VS Code|导入/);
  const add=dialog.locator('[data-launch=add]');await add.hover();
  if(info.project.name==='chromium')await page.screenshot({path:info.outputPath('manual-setup.png')});
  await add.click();await dialog.locator('[name=name]').fill('示例服务');
  await dialog.locator('[name=baseUrl]').fill('https://fixture.invalid/v1');
  await dialog.locator('[name=modelId]').fill('chat');await dialog.locator('[name=modelId]').press('Enter');
  await dialog.locator('button[type=submit]').click();await expect(primary).toBeEnabled();
  await expect(dialog.locator('.provider-list')).toContainText('示例服务');
  await expect(dialog).not.toContainText(/VS Code|导入/);
  await primary.click();await pick(dialog.locator('[name=reasoningEffort]'),'xhigh');await back.click();
  await expect(dialog).toHaveAttribute('data-step','3');await primary.click();await expect(dialog.locator('[name=reasoningEffort]')).toHaveAttribute('value','xhigh');
  expect(requests('add_provider')).toHaveLength(1);expect(requests('download_setup')).toHaveLength(1);expect(errors).toEqual([]);
});

test('actual component bytes drive the total, with verification separate from readiness', async ({page},info) => {
  const {dialog,primary,row,requests,errors} = await desktop(page,'cancel');
  await primary.click(); await expect(primary).toHaveText('下载安装');
  await primary.click();
  const bar = dialog.getByRole('progressbar',{name:'下载进度'});
  await expect(bar).toHaveAttribute('value','0');
  await expect(bar).toHaveAttribute('max','389014379');
  await page.evaluate(() => {
    const report = Reflect.get(window,'downloadProgress');
    report({component:'cli',received:78549311});
    report({component:'node',received:20000000});
    report({component:'npx',received:2714849});
    report({component:'chromium',received:89638555});
    report({component:'cli',received:7});
    report({component:'node',received:999999999});
  });
  await expect(bar).toHaveAttribute('value','190902715');
  await expect(dialog.locator('.setup-download strong')).toHaveText('49%');
  await expect(row('cli')).toContainText('50%');
  await expect(row('node')).toContainText('40%');
  await expect(row('npx')).toContainText('下载完成');
  await expect(row('chromium')).toContainText('50%');
  await page.screenshot({path:info.outputPath('progress.png')});
  await page.setViewportSize({width:320,height:740});
  await bar.scrollIntoViewIfNeeded();
  await expect(bar).toBeInViewport({ratio:1});
  expect(await dialog.evaluate(node => node.scrollWidth-node.clientWidth)).toBeLessThanOrEqual(1);
  await page.screenshot({path:info.outputPath('progress-narrow.png')});
  await page.evaluate(() => {
    const report = Reflect.get(window,'downloadProgress');
    report({component:'chromium',received:179277110});
    report({component:'cli',received:157098622}); report({component:'node',received:49923798});
  });
  await expect(dialog.getByRole('status')).toHaveText('正在校验并安装…');
  await expect(primary).toHaveCount(0); await expect(dialog.locator('[data-ready=true]')).toHaveCount(0);
  await dialog.getByRole('button',{name:'取消下载'}).click();
  await expect(primary).toHaveText('下载安装');
  await page.evaluate(()=>Reflect.get(window,'downloadProgress')({component:'node',received:123}));
  await expect(bar).toHaveCount(0); expect(requests('finish_setup')).toHaveLength(0); expect(errors).toEqual([]);
});

test('saved restricted access is retained and image picker shows all configured models',async({page},info)=>{
  const {dialog,primary,saved,errors}=await desktop(page,'installed');
  for (const step of ['2','3','4']) { await primary.click(); await expect(dialog).toHaveAttribute('data-step',step); }
  await expect(dialog.locator('#setup-access')).toHaveText('受限访问');
  await expect(dialog).toContainText('请只选择支持图片生成的模型。');
  await dialog.locator('[name=image]').click();
  await expect(dialog.getByRole('option')).toHaveText(['暂不设置','示例服务 · chat','示例服务 · flow','示例服务 · compact','示例服务 · image']);
  await page.screenshot({path:info.outputPath('image.png'),animations:'disabled'});
  await dialog.getByRole('option',{name:'示例服务 · image'}).click();
  await primary.click(); await expect(dialog).toHaveCount(0);
  expect(saved()?.policy.permissionMode).toBe('acceptEdits'); expect(saved()?.image?.modelId).toBe('image'); expect(errors).toEqual([]);
});

test('disabled providers do not unlock defaults',async({page})=>{
  const {dialog,primary,requests}=await desktop(page,'disabled');await primary.click();await expect(dialog.locator('[data-ready=true]')).toHaveCount(4);
  await primary.click();await expect(dialog).toHaveAttribute('data-step','3');await expect(primary).toBeDisabled();expect(requests('workspace_defaults')).toEqual([]);
});

test('stale environment on finish returns to review and only repairs npx',async({page})=>{
  const {dialog,primary,batches,setup,errors}=await desktop(page,'stale');
  for (const step of ['2','3','4']) {await primary.click();await expect(dialog).toHaveAttribute('data-step',step);}
  await primary.click();await expect(dialog.getByRole('alert')).toHaveText('设置已变化，请重新检测。');await expect(primary).toBeDisabled();
  await dialog.locator('.recheck').click();await expect(primary).toHaveText('下载安装');await primary.click();await expect(primary).toHaveText('下一步');
  expect(batches).toEqual([['npx']]);expect(setup.finished).toBe(false);expect(errors).toEqual([]);
});

test('German 320 px: all stages fit with long provider and model names',async({page},info)=>{
  const {dialog,primary,language,region,errors}=await desktop(page,'narrow');
  await expect(language).toHaveAttribute('value','de');await expect(region).toHaveAttribute('value','international');
  for(const step of ['1','2','3','4']){
    await expect(dialog).toHaveAttribute('data-step',step);
    if(step==='2') await expect(dialog.locator('[data-component]')).toHaveCount(4);
    expect(await dialog.evaluate(e=>e.scrollWidth-e.clientWidth)).toBeLessThanOrEqual(1);
    await page.screenshot({path:info.outputPath(`narrow-${step}.png`)});
    if(step==='4') {
      const choices = dialog.getByRole('listbox');
      await dialog.locator('[name=normal]').click();
      await expect(choices).toBeInViewport({ratio:1});
      expect(await choices.evaluate(el => el.scrollWidth - el.clientWidth)).toBeLessThanOrEqual(1);
      await page.screenshot({path:info.outputPath('models-open.png'), animations:'disabled'});
      await page.keyboard.press('End'); await page.keyboard.press('Enter');
      await expect(dialog.locator('[name=normal]')).toHaveAttribute('title',/ · image$/);
      const permission = dialog.locator('#setup-access');
      await permission.click();
      const menu = dialog.locator('.lls-access-menu');
      await expect(menu).toBeInViewport({ratio:1});
      await expect(menu.locator('[aria-pressed=true] strong')).toHaveText('Vollzugriff');
      expect(await menu.evaluate(el=>el.scrollWidth-el.clientWidth)).toBeLessThanOrEqual(1);
      await page.screenshot({path:info.outputPath('access-narrow.png')});
      await page.keyboard.press('Escape');
      await expect(menu).toHaveCount(0); await expect(permission).toBeFocused();
      await expect(dialog).toHaveAttribute('data-step','4');
    }
    if(step==='2'){await primary.click();await expect(dialog.locator('[data-ready=true]')).toHaveCount(4);}
    await primary.scrollIntoViewIfNeeded();await expect(primary).toBeInViewport({ratio:1});await primary.click();
  }
  await expect(dialog).toHaveCount(0);expect(errors).toEqual([]);
});
