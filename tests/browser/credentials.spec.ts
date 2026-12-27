import { expect, test, type Locator, type Page } from '@playwright/test';
import { languages, translator, type Language } from '../../src/i18n/index.ts';

const codes = Object.keys(languages) as Language[];
const trigger = (page: Page) => page.frameLocator('iframe').locator('[data-role=project-credentials]');
const panel = (page: Page) => page.locator('.credential-panel');
const category = (page: Page, id: string) => page.locator(`[data-category="${id}"]`);
const button = (page: Page, name: string) => panel(page).getByRole('button', {name, exact:true});
const pick = async (page: Page, name: string, value: string) => {
  await panel(page).locator(`[name=${name}]`).click();
  await panel(page).locator(`[role=option][data-value="${value}"]`).click();
};

/** The main page alone receives a mock native port. Never retain an input value in the fixture. */
async function desktop(page: Page, language: Language = 'zh-cn', size = 'normal', locked = false) {
  const errors: string[] = [];
  page.on('pageerror', e => errors.push(e.name));
  page.on('request', req => { if (req.url().startsWith('http') && new URL(req.url()).hostname !== '127.0.0.1') errors.push('non-loopback'); });
  await page.addInitScript(({language,size,locked}) => {
    if (window !== top) return;
    const projectId = crypto.randomUUID(), other = crypto.randomUUID();
    const states = ['main','parallel'].map((chatArea,i) => ({projectId,chatArea,generation:i+1,conversationId:crypto.randomUUID(),contextGeneration:1,pid:i+701,cwd:'/demo/site',status:'idle',executionReady:true,queueVersion:1}));
    const projects = [{projectId,displayName:'Credential fixture',path:'/demo/site',state:'open',runtimes:states},
      {projectId:other,displayName:'Other project',path:'/demo/other',state:'open',runtimes:states.map(s=>({...s,projectId:other}))}];
    const row = (id:string,name:string,urlPrefix:string,key?:string) => ({id, name, urlPrefix, description:`Use ${id}`, domain:new URL(urlPrefix).hostname,
      revision:crypto.randomUUID(), enabled:true, sourceRevoked:false, source:id==='admin-token'?'automatic':'user', inject:key?'header':'body', ...(key?{key}:{})});
    const rows = [row('user-login','用户中心登录','https://example.com/user/'), row('admin-login','管理中心登录','https://example.com/admin/'),
      row('admin-token','管理中心 Token','https://example.com/admin/','Authorization'),row('test-api','接口测试密钥','https://api.example.com/v1/','X-API-Key')];
    let scope = {projectId,view:crypto.randomUUID()}, revision = crypto.randomUUID();
    let serial = 0, index = 0, channel = 0;
    const callbacks = new Map<number,(data:unknown)=>void>();
    let selected = 'main', selection = crypto.randomUUID();
    const forms: Record<string,any> = {};
    const request = (area:string,ms=240000,notify=true) => {
      const status=states.find(s=>s.chatArea===area)!;
      const form={requestId:crypto.randomUUID(),owner:{projectId,chatArea:area,executionId:crypto.randomUUID(),generation:status.generation},
        queueId:status.conversationId,contextGeneration:1,expiresAt:Date.now()+ms,revision,
        fields:{id:`fill-${area}`,name:`<b>${area}</b>`,description:'Local fixture',urlPrefix:'https://example.invalid:8443/admin/',inject:'header',key:'Authorization'}};
      forms[area]=form;
      if(notify) callbacks.get(channel)?.({index:index++,message:{type:'credentials/request',requestId:form.requestId}});
    };
    const state = { request, delayPicker:false, delayList:false, resolves:0, owner:'', cancelled:0, delayReply:false, fault:'', saveFault:'', recovery:'', writes:0, reads:0, unlocks:0, sent:false, exact:false, kind:'', hold:false,
      reload() {
        const form = forms.main;
        if (form) sessionStorage.setItem('synthetic-request',JSON.stringify({requestId:form.requestId,expiresAt:form.expiresAt}));
      },
      revoke(reason:string) {
        const child=rows.find(r=>r.id==='admin-token' && r.source==='automatic');
        if (child) Object.assign(child,{sourceRevoked:true,revocation:reason});
        this.change();
      },
      release:undefined as undefined | (()=>void), change() {
        revision = crypto.randomUUID();
        callbacks.get(channel)?.({index:index++,message:{type:'credentials/changed',projectId:scope.projectId,revision}});
      } };
    const view = () => structuredClone(state.recovery ? { state:'recovery', reason:state.recovery, scope, revision, count:rows.length } :
      { state:'ready', scope, revision, affected:0, rows:scope.projectId === projectId ? rows : [] });
    if (location.protocol==='http:') {
      const saved = sessionStorage.getItem('synthetic-request');
      if (saved) {
        sessionStorage.removeItem('synthetic-request');
        request('main',240000,false); Object.assign(forms.main,JSON.parse(saved));
      }
    }
    Object.assign(window, {isTauri:true, credentialFixture:state, __TAURI_INTERNALS__:{
      transformCallback: (cb:(data:unknown)=>void) => { callbacks.set(++serial,cb); return serial; }, unregisterCallback:()=>{},
      async invoke(cmd:string, args:any) {
        if (cmd==='list_projects') return {vault:locked?'locked':'ready',projects,lastWorkspace:{projectId,chatArea:'main'},setup:{finished:true}};
        if (cmd==='choose_workspace') {
          if (state.delayPicker) await new Promise<void>(resolve=>{state.release=resolve;});
          return {...projects[0],detachedCredentials:state.recovery==='restoreRequired'};
        }
        if (cmd==='remember_workspace') {
          if (selected !== args.chatArea || scope.projectId!==args.projectId) selection=crypto.randomUUID();
          selected=args.chatArea;
          if (scope.projectId !== args.projectId) scope={projectId:args.projectId,view:crypto.randomUUID()}; return;
        }
        if (cmd==='credential_pending') {
          if (args.projectId!==scope.projectId || args.chatArea!==selected) throw 'scopeMismatch';
          const pending=forms[selected];
          if (pending && (pending.expiresAt<=Date.now() || pending.revision!==revision)) delete forms[selected];
          return structuredClone({view:selection,pending:forms[selected]??null,otherPending:!!forms[selected==='main'?'parallel':'main']});
        }
        if (cmd==='credential_resolve') {
          const form=forms[selected];
          if(!form || args.view!==selection || args.projectId!==scope.projectId || args.chatArea!==selected || form.requestId!==args.requestId || form.revision!==args.revision) throw 'scopeMismatch';
          state.resolves++;
          if (state.delayReply) await new Promise<void>(resolve=>{state.release=resolve;});
          if (state.saveFault) throw state.saveFault;
          if (args.decision.kind==='save') {
            const a=args.decision;
            state.exact=a.value.text==='Basic  test-mark' && a.fields.id==='changed' && a.fields.urlPrefix==='http://[::1]:8010/v2/';
            state.writes++;
          } else if (args.decision.kind==='cancel') state.cancelled++;
          else throw 'invalidRequest';
          state.owner=selected; delete forms[selected]; return;
        }
        if (cmd==='load_preferences') return {language,size,theme:'system',uiFont:'system',chatFont:'inherit'};
        if (cmd==='list_providers') return [];
        if (cmd==='runtime_states') return states;
        if (cmd==='load_area') return {...args,state:'open',messages:[],selection:{normal:null,taskFlow:null,compaction:null},
          policy:{reasoningEffort:'auto',autoCompact:false,permissionMode:'acceptEdits'},draft:{text:'',attachments:[]},queue:{queueId:args.chatArea,version:1,paused:null,items:[]}};
        if (cmd==='credential_vault') { if (args.retry) { state.unlocks++; locked=false; } return locked?'locked':'ready'; }
        if (cmd==='watch_credentials') { channel=args.events.id; index=0; return; }
        if (cmd==='mcp_service_status') return {instances:[],lost:[]};
        if (cmd==='mcp_service_list') return { revision:'r1', rows:[{label:'example',kind:'http',enabled:true,ready:true,tools:1}],usage:{tools:1,tokens:4,maxTools:100,maxTokens:20000} };
        if (!cmd.startsWith('credential_')) { if (cmd==='submit_execution') state.sent=true; return null; }
        if (locked) throw 'locked';
        if (cmd==='credential_list') {
          if (args.projectId!==scope.projectId) throw 'scopeMismatch';
          state.reads++;
          if(state.fault) throw state.fault;
          const snapshot = view();
          if(state.delayList) await new Promise<void>(resolve=>{state.release=resolve;});
          return snapshot;
        }
        if (args.scope.view!==scope.view || args.scope.projectId!==scope.projectId || scope.projectId!==projectId) throw 'scopeMismatch';
        if (args.revision!==revision) throw 'staleRevision';
        const a=args.action;
        const pos=rows.findIndex(r=>r.id===a.id);
        if (cmd==='credential_save') {
          if (state.saveFault) throw state.saveFault;
          if (state.hold) await new Promise<void>(resolve=>{ state.release=resolve; });
          if(a.kind==='create' && rows.some(r=>r.id.toLowerCase()===a.fields.id.toLowerCase())) throw 'duplicate';
          if (a.value?.json !== undefined) {
            try { JSON.parse(a.value.json); } catch { throw {invalidJson:{line:2,column:5}}; }
          }
          const next = {...a.fields,domain:new URL(a.fields.urlPrefix).hostname,revision:crypto.randomUUID(),enabled:rows[pos]?.enabled??true,
            bodyFormat:a.fields.inject!=='body'?undefined:a.kind==='keep'?Reflect.get(rows[pos]!,'bodyFormat'):a.value.json!==undefined?'json':'text',
            source:a.kind==='keep'?rows[pos]?.source:'user',sourceRevoked:false};
          state.kind=a.kind;
          state.exact=a.kind==='keep' ? !('value' in a) : a.value.text==='fixture-raw' || a.value.text==='Basic  fixture' || a.value.json==='{"test":true}';
          if (pos===-1) rows.push(next); else rows[pos]=next;
        } else if (cmd==='credential_switch') rows[pos]!.enabled=a.enabled;
        else if (cmd==='credential_remove') rows.splice(pos,1);
        else if (cmd==='credential_clear' && a.confirmedCount===rows.length) rows.length=0;
        else if (cmd==='credential_restore' && state.recovery) {
          if (state.recovery==='restoreRequired' ? a!=='restore' && a!=='clear' : a!=='setAside') throw 'recoveryConflict';
          if(a!=='restore') rows.length=0; state.recovery='';
        }
        else throw 'unexpected';
        state.writes++; state.change(); return view();
      },
    }});
  }, {language,size,locked});
  await page.setViewportSize({width:1280,height:860});
  await page.goto('/'); await expect(trigger(page)).toBeVisible();
  return errors;
}

async function settings(page: Page) {
  if (!await page.locator('.gear-anchor > button').isVisible()) await page.locator('.topbar > .icon-button').first().click();
  await page.locator('.gear-anchor > button').click(); await page.locator('[data-menu=settings]').click();
}

async function fits(node:Locator) {
  await expect(node).toBeVisible();
  expect(await node.evaluate(el=>Math.max(el.scrollWidth-el.clientWidth,document.documentElement.scrollWidth-innerWidth))).toBeLessThanOrEqual(1);
}
const update = (page:Page, patch:object) => page.evaluate(data=>{Object.assign(Reflect.get(window,'credentialFixture'),data);},patch);
const counter = (page:Page, key:string) => page.evaluate(key=>Reflect.get(window,'credentialFixture')[key],key);
const refresh = (page:Page) => page.evaluate(()=>Reflect.get(window,'credentialFixture').change());

const offer = (page:Page, area='main', ms=240000, notify=true) => page.evaluate(({area,ms,notify})=>{
  Reflect.get(window,'credentialFixture').request(area,ms,notify);
}, {area,ms,notify});

test('P02: dedicated local form, editable prefill, exact value and one save', async({page},info)=>{
  const errors=await desktop(page);
  const draft=page.frameLocator('iframe').locator('[data-role=composer]'); await draft.fill('existing draft');
  await offer(page);
  const dialog=page.locator('.credential-request'), field=dialog.locator('[data-sensitive]');
  await expect(dialog).toContainText('由当前对话发起'); await expect(dialog).toContainText('Credential fixture');
  await expect(dialog.locator('[name=urlPrefix]')).toBeFocused();
  await expect(dialog.locator('[name=name]')).toHaveValue('<b>main</b>'); await expect(dialog.locator('b')).toHaveCount(0);
  await expect(field).toHaveValue(''); await expect(field).toHaveAttribute('type','password');
  await expect(dialog).toContainText('你填写的内容会发送到这个地址');
  await dialog.locator('[name=id]').fill('changed');
  await dialog.locator('[name=urlPrefix]').fill('http://[::1]:8010/v2/');
  await expect(dialog.locator('bdi')).toHaveText('http://[::1]:8010/v2/');
  await expect(dialog).toContainText('HTTP 传输不加密'); await button(page,'保存').hover();
  await dialog.screenshot({path:info.outputPath('fill-normal.png')});
  await field.fill('Basic  test-mark');
  await update(page,{delayReply:true}); await button(page,'保存').click();
  await expect(button(page,'正在保存…')).toBeDisabled(); await page.keyboard.press('Escape');
  await dialog.locator('form').evaluate(el=>(el as HTMLFormElement).requestSubmit());
  expect(await counter(page,'resolves')).toBe(1);
  await page.evaluate(()=>Reflect.get(window,'credentialFixture').release()); await expect(dialog).toHaveCount(0);
  expect(await counter(page,'writes')).toBe(1); expect(await counter(page,'exact')).toBe(true);
  expect(await counter(page,'owner')).toBe('main'); expect(await counter(page,'sent')).toBe(false);
  await expect(draft).toHaveValue('existing draft');
  await expect(page.frameLocator('iframe').locator('body')).not.toContainText('test-mark');
  expect(await page.evaluate(()=>[localStorage,sessionStorage].every(s=>!JSON.stringify(s).includes('test-mark')))).toBe(true);
  expect(errors).toEqual([]);
});

test('F04: a changed revision removes the other draft without waiting for submit',async({page})=>{
  const errors=await desktop(page);
  await offer(page);
  const field=page.locator('.credential-request [data-sensitive]');
  await field.fill('discard-revision');const old=await field.elementHandle();
  await refresh(page);
  await expect(field).toHaveCount(0,{timeout:1500});
  expect(await old?.evaluate(el=>(el as HTMLInputElement).value)).toBe('');
  expect(await counter(page,'resolves')).toBe(0);
  expect(await counter(page,'writes')).toBe(0);expect(errors).toEqual([]);
});

test('P19: simultaneous areas, lost event, switch, reload, cancel and timeout',async({page},info)=>{
  const errors=await desktop(page);
  const draft=page.frameLocator('iframe').locator('[data-role=composer]'); await draft.focus();
  const dialog=page.locator('.credential-request'), field=dialog.locator('[data-sensitive]');
  const note=page.locator('.credential-pending');
  await offer(page,'parallel',240000,false);
  await expect(note).toContainText('并行任务区有待填写的凭据',{timeout:8000});
  await expect(draft).toBeFocused(); await expect(dialog).toHaveCount(0);
  await offer(page); await expect(dialog.locator('[name=id]')).toHaveValue('fill-main');
  await expect(dialog).toContainText('并行任务区有待填写的凭据');
  await field.fill('discard-first'); const old=await field.elementHandle();
  await dialog.getByRole('button',{name:'稍后填写'}).click(); await button(page,'放弃修改').click();
  await expect(dialog).toHaveCount(0); expect(await old?.evaluate(el=>(el as HTMLInputElement).value==='')).toBe(true);
  await note.getByText('并行任务区有待填写的凭据').click();
  await expect(dialog.locator('[name=id]')).toHaveValue('fill-parallel'); await expect(field).toHaveValue('');
  await dialog.locator('.dialog-top button').click(); await expect(dialog).toHaveCount(0);
  expect(await counter(page,'cancelled')).toBe(1); expect(await counter(page,'owner')).toBe('parallel');
  await note.getByText('主工作区有待填写的凭据').click(); await expect(dialog.locator('[name=id]')).toHaveValue('fill-main');
  await expect(field).toHaveValue(''); await field.fill('discard-second');
  await page.evaluate(()=>Reflect.get(window,'credentialFixture').reload()); await page.reload();
  await expect(dialog.locator('[name=id]')).toHaveValue('fill-main'); await expect(field).toHaveValue('');
  await page.setViewportSize({width:320,height:740});await page.emulateMedia({colorScheme:'dark'});
  await fits(dialog); await dialog.screenshot({path:info.outputPath('fill-narrow.png')});
  await field.focus(); await page.keyboard.press('Escape'); await expect(dialog).toHaveCount(0);
  expect(await counter(page,'cancelled')).toBe(1);
  await offer(page,'main',1800); await field.fill('discard-third');
  await expect(dialog).toHaveCount(0,{timeout:6000}); expect(await counter(page,'writes')).toBe(0);
  expect(await counter(page,'resolves')).toBe(1); expect(errors).toEqual([]);
});

for (const language of codes) test(`P02: ${language} · form scope and guarded cancellation at large size`,async({page},info)=>{
  test.setTimeout(60000);
  const errors=await desktop(page,language,'largest'); const t=translator(language);
  const dialog=page.locator('.credential-request');
  const target='https://'+'subdomain-'.repeat(5)+'example.'+'long-'.repeat(9)+'example.invalid:8443/'+'path/'.repeat(19);
  for (const colorScheme of ['light','dark'] as const) {
    await page.emulateMedia({colorScheme}); await offer(page);
    await expect(dialog).toContainText(t('由当前对话发起'));
    await dialog.locator('[name=urlPrefix]').fill(target);
    for (const width of [1280,460,320]) {
      await page.setViewportSize({width,height:width===1280?860:740});
      await fits(dialog); await fits(dialog.locator('.credential-target')); await fits(dialog.locator('.mcp-body'));
      const preview=dialog.locator('bdi'); await expect(preview).toHaveText(target);
      await preview.evaluate(el=>el.scrollIntoView({block:'center'})); await expect(preview).toBeInViewport({ratio:1});
      await expect(dialog.locator('[type=submit]')).toBeInViewport();
      if (language==='de' && colorScheme==='dark') await dialog.screenshot({path:info.outputPath(`fill-${width}.png`)});
    }
    await dialog.locator('[data-sensitive]').fill('discard'); await pick(page,'inject','body');
    await button(page,t('确认切换')).click();await expect(dialog.locator('[data-sensitive]')).toHaveValue('');
    await pick(page,'format','text'); await dialog.locator('[data-sensitive]').fill('line 1\nline 2');
    await dialog.locator('.dialog-top button').click(); await expect(button(page,t('继续编辑'))).toBeFocused();
    await button(page,t('放弃修改')).click(); await expect(dialog).toHaveCount(0);
  }
  expect(await counter(page,'cancelled')).toBe(2); expect(await counter(page,'writes')).toBe(0); expect(errors).toEqual([]);
});

test('credentials: Settings requires an open local project', async ({page}) => {
  await page.goto('/'); await settings(page); await category(page,'credentials').click();
  await expect(page.locator('.settings-content')).toContainText('请先打开一个本地项目。');
  await expect(panel(page)).toHaveCount(0);
});

test('credentials: two entry points, filters, switches, removal, focus and project isolation',async({page},info)=>{
  const errors=await desktop(page);
  const chat=page.frameLocator('iframe');
  const draft=chat.locator('[data-role=composer]'); await draft.fill('unchanged draft');
  const mcp=chat.locator('[data-role=mcp-tools]'); await mcp.hover(); await mcp.click();
  const reference=page.locator('.mcp-panel'); await expect(reference.locator('.provider-row')).toBeVisible();
  const metrics = (node:Locator) => node.evaluate(el=>{
    const style=getComputedStyle(el);return [style.fontSize,style.minHeight,style.borderRadius,style.backgroundColor];
  });
  const base=await metrics(reference.locator('.settings-switch'));
  await page.locator('dialog').screenshot({path:info.outputPath('mcp.png')});
  await page.keyboard.press('Escape'); await trigger(page).hover(); await trigger(page).click();
  const root=panel(page), domain=root.locator('[name=domain]');
  await expect(root.locator('[data-credential]')).toHaveCount(4);
  expect(await metrics(root.locator('.settings-switch').first())).toEqual(base);
  await page.locator('dialog').screenshot({path:info.outputPath('list.png')});
  await domain.press('Enter');
  await expect(root.getByRole('option')).toHaveText(['全部域名（4）','api.example.com (1)','example.com (3)']);
  await root.getByRole('option').last().hover(); await domain.press('End'); await domain.press('Enter'); await expect(domain).toBeFocused();
  await pick(page,'source','automatic'); await expect(root.locator('[data-credential]')).toHaveCount(1);
  await expect(root.locator('[data-credential=admin-token]')).toBeVisible();
  await root.getByRole('switch').click(); await expect(root.getByRole('switch')).not.toBeChecked();
  await expect(domain).toHaveText('example.com (3)');
  await root.getByRole('searchbox').fill('Use admin-token'); await expect(root.locator('[data-credential]')).toHaveCount(1);
  await root.getByRole('searchbox').fill(''); await pick(page,'source','user'); await expect(root.locator('[data-credential]')).toHaveCount(2);
  await root.getByRole('searchbox').fill('用户中心'); await expect(root.locator('[data-credential=user-login]')).toBeVisible();
  await root.getByRole('searchbox').fill('missing'); await button(page,'清除筛选').click(); await expect(root.locator('[data-credential]')).toHaveCount(4);
  await expect(root.getByRole('searchbox')).toBeFocused();
  const edit = root.locator('[data-credential-action="edit:test-api"]');
  await edit.click(); await root.locator('[name=urlPrefix]').fill('https://example.com:8443/admin/');
  await root.locator('[data-sensitive]').fill('fixture-raw'); await button(page,'保存').click(); await expect(edit).toBeFocused();
  await domain.click(); await expect(root.getByRole('option')).toHaveText(['全部域名（4）','example.com (4)']);
  await page.keyboard.press('Escape'); await expect(edit).toContainText('https://example.com:8443/admin/');
  await edit.click(); await root.locator('[name=urlPrefix]').fill('https://api.example.com/v1/');
  await root.locator('[data-sensitive]').fill('fixture-raw'); await button(page,'保存').click(); await expect(edit).toBeFocused();
  await pick(page,'domain','api.example.com'); await button(page,'清空本项目凭据').click();
  await expect(root.getByRole('alertdialog')).toContainText('全部 4 条'); await page.keyboard.press('Escape');
  await expect(button(page,'清空本项目凭据')).toBeFocused();
  await root.locator('.credential-remove').click(); await button(page,'确认').click();
  await expect(domain).toHaveText('全部域名（3）'); await expect(root).toContainText('该域名已无凭据');
  await page.keyboard.press('Escape'); await expect(draft).toHaveValue('unchanged draft');
  await settings(page); await category(page,'credentials').click(); await expect(root.locator('[data-credential]')).toHaveCount(3);
  await expect(root.locator('[data-credential=admin-token] [role=switch]')).not.toBeChecked();
  await page.keyboard.press('Escape'); await page.locator('[data-area=main]').nth(1).click();
  await expect(page.locator('.destination')).toContainText('Other project');
  await trigger(page).click(); await expect(root).toContainText('还没有凭据'); await expect(root).not.toContainText('admin-token');
  expect(await counter(page,'sent')).toBe(false);expect(errors).toEqual([]);
});

test('F05: reopening and replacing a JSON-looking raw body preserves text mode',async({page})=>{
  const errors=await desktop(page);await trigger(page).click();
  const root=panel(page), edit=root.locator('[data-credential-action="edit:user-login"]');
  await edit.click();await pick(page,'format','text');
  await root.locator('[data-sensitive]').fill('{"text":1}');await button(page,'保存').click();
  await edit.click();await expect(root.locator('[name=format]')).toHaveText('原始文本');
  await expect(root.locator('[data-sensitive]')).toHaveValue('');
  await root.locator('[data-sensitive]').fill('fixture-raw');await button(page,'保存').click();
  await expect(edit).toBeFocused();expect(await counter(page,'exact')).toBe(true);
  await edit.click();await expect(root.locator('[name=format]')).toHaveText('原始文本');expect(errors).toEqual([]);
});

test('credentials: editor, exact values, validation, close guard, takeover and conflicts',async({page},info)=>{
  const errors=await desktop(page); await settings(page); await category(page,'providers').click();
  await page.getByRole('button',{name:'添加供应商',exact:true}).click();
  const inputStyle=(node:Locator)=>node.evaluate(el=>{const css=getComputedStyle(el);return [css.padding,css.borderRadius,css.borderWidth,css.backgroundColor];});
  const base=await inputStyle(page.locator('input[name=apiKey]'));
  await page.locator('.settings-dialog').screenshot({path:info.outputPath('providers.png')});
  await category(page,'credentials').click(); await button(page,'新增凭据').click();
  const root=panel(page), field=(name:string)=>root.locator(`[name=${name}]`), value=root.locator('[data-sensitive]');
  await expect(field('id')).toBeFocused();
  expect(await inputStyle(value)).toEqual(base); await expect(value).toHaveAttribute('type','password');
  await expect(value).toHaveAttribute('autocomplete','off'); await expect(value).toHaveAttribute('spellcheck','false');
  await field('id').fill('extra'); await field('name').fill('Local'); await field('urlPrefix').fill('http://[::1]:8020/test/');
  await expect(root.locator('.credential-target')).toContainText('http://[::1]:8020/test/'); await expect(root).toContainText('HTTP 传输不加密');
  await field('key').fill('Authorization');
  await page.locator('.settings-dialog').screenshot({path:info.outputPath('editor.png')});
  await value.fill('fixture-raw'); await category(page,'general').click(); await expect(button(page,'继续编辑')).toBeFocused();
  await button(page,'继续编辑').click(); await expect(value).toHaveValue('fixture-raw');
  await pick(page,'inject','body'); await expect(root.getByRole('alertdialog')).toContainText('将清除'); await button(page,'确认切换').click();
  await expect(value).toHaveValue(''); await value.fill('{\n"值":?hidden-marker}'); await button(page,'保存').click();
  const problem = root.locator('.mcp-footer [role=alert]');
  await expect(problem).toContainText('JSON 对象第 2 行第 5 列'); await expect(problem).not.toContainText('hidden-marker');
  await expect(value).toBeFocused(); expect(await value.evaluate((el:HTMLTextAreaElement)=>el.selectionStart)).toBe(6);
  expect(await value.evaluate((field: HTMLTextAreaElement) => {
    field.select();
    return ['copy','cut','dragstart'].every(type => !field.dispatchEvent(new Event(type,{bubbles:true,cancelable:true})));
  })).toBe(true);
  expect(await page.evaluate(()=>[localStorage,sessionStorage].every(storage=>!JSON.stringify(storage).includes('hidden-marker')))).toBe(true);
  expect(await counter(page,'writes')).toBe(0);
  const oldField=await value.elementHandle();
  if (!oldField) throw new Error('Missing credential field');
  await value.fill('{"test":true}'); await button(page,'保存').click();
  const saved=root.locator('[data-credential-action="edit:extra"]'); await expect(saved).toBeFocused(); expect(await counter(page,'exact')).toBe(true);
  expect(await oldField.evaluate(el => !el.isConnected && (el as HTMLTextAreaElement).value==='')).toBe(true);
  await oldField.dispose();
  await saved.click();await expect(value).toHaveValue(''); await field('name').fill('Renamed'); await button(page,'保存').click();
  await expect(saved).toContainText('Renamed');expect(await counter(page,'kind')).toBe('keep'); expect(await counter(page,'exact')).toBe(true);
  await root.locator('[data-credential-action="edit:admin-token"]').click(); await expect(root).toContainText('AI 不再自动更新');
  await value.fill('Basic  fixture'); await button(page,'保存').click(); await expect(root.locator('[data-credential=admin-token]')).toContainText('用户');
  expect(await counter(page,'kind')).toBe('replace'); expect(await counter(page,'exact')).toBe(true);
  await saved.click(); await value.fill('transient'); await refresh(page); await expect(root.getByRole('alert').last()).toContainText('已更改');
  await expect(button(page,'保存')).toBeDisabled(); await expect(value).toHaveValue(''); await expect(button(page,'取消')).toBeFocused();
  await page.keyboard.press('Escape'); await button(page,'放弃修改').click();
  await saved.click(); await expect(value).toHaveValue('');await field('description').fill('new');await page.locator('.settings-close').click();
  await button(page,'放弃修改').click(); await expect(page.locator('dialog[open]')).toHaveCount(0);
  await expect(page.frameLocator('iframe').locator('body')).not.toContainText('transient');expect(errors).toEqual([]);
});

for (const language of codes) test(`P03 P08: ${language} · revoked automatic credential and user takeover`,async({page},info)=>{
  const errors=await desktop(page,language,'largest'), t=translator(language);
  await trigger(page).click();
  const root=panel(page), row=root.locator('[data-credential=admin-token]'), edit=row.locator('.provider-row'), secret=root.locator('[data-sensitive]');
  await edit.click(); await expect(secret).toHaveValue('');
  await root.locator('[name=name]').fill('Renamed'); await button(page,t('保存')).click();
  await expect(row).toContainText(t('自动')); await expect(edit).toBeFocused();
  const states=[['sourceDisabled','来源凭据已停用'],['authorityChanged','原授权已失效'],['sourceRemoved','来源凭据已删除'],['cookieEnded','Cookie 已过期或撤销']] as const;
  for(const [i,[reason,label]] of states.entries()) {
    const width=[1280,460,320,320][i]!;
    await page.setViewportSize({width,height:800}); await page.emulateMedia({colorScheme:i%2?'dark':'light'});
    await page.evaluate(reason=>Reflect.get(window,'credentialFixture').revoke(reason),reason);
    await expect(row).toContainText(t(label)); await expect(row.getByRole('switch')).toBeDisabled();
    await expect(row.getByRole('switch')).not.toBeChecked(); await fits(root);await fits(row);
    await edit.hover();await edit.focus();
    if(language==='de'||language==='zh-cn') await page.locator('.panel-dialog').screenshot({path:info.outputPath(`revoked-${language}-${reason}.png`)});
    await edit.press('Enter');await expect(secret).toHaveValue('');
    const alert=root.locator('.mcp-body [role=alert]'); await alert.scrollIntoViewIfNeeded(); await expect(alert).toContainText(t(label));
    await expect(alert).toContainText(t('旧值无法再使用。填写新值后保存即可接管。')); await fits(root.locator('.mcp-body'));
    await expect(root).toContainText(t('更换凭据值后归你管理，AI 不再自动更新。'));
    await expect(button(page,t('保存'))).toBeInViewport();
    if(language==='de'||language==='zh-cn') await page.locator('.panel-dialog').screenshot({path:info.outputPath(`takeover-${language}-${reason}.png`)});
    if(i!==states.length-1){await button(page,t('取消')).click();await expect(edit).toBeFocused();}
  }
  await secret.fill('Basic  fixture');await button(page,t('保存')).press('Enter');
  await expect(row).toContainText(t('用户'));await expect(row.getByRole('switch')).toBeEnabled();
  await expect(root).toContainText(t('已改为由你管理，AI 不再自动更新。'));await fits(root);
  expect(await counter(page,'kind')).toBe('replace');expect(await counter(page,'exact')).toBe(true);
  await edit.click();await expect(secret).toHaveValue('');await expect(root.locator('.mcp-body [role=alert]')).toHaveCount(0);
  await expect(root).not.toContainText(t('更换凭据值后归你管理，AI 不再自动更新。'));
  expect(await counter(page,'sent')).toBe(false);expect(errors).toEqual([]);
});

test('credentials: P11 lock, retry, duplicate, loading and explicit clearing',async({page})=>{
  const errors=await desktop(page,'zh-cn','normal',true);await trigger(page).click();
  const root=panel(page);
  await expect(root).toContainText('凭据库已锁定'); expect(await counter(page,'reads')).toBe(0);
  await update(page,{fault:'native diagnostic must stay hidden'}); await button(page,'重试解锁').click();
  await expect(root.getByRole('alert')).toContainText('无法读写');await expect(root).not.toContainText('native diagnostic');
  expect(await counter(page,'unlocks')).toBe(1); await update(page,{fault:''}); await button(page,'重试').click();
  await button(page,'新增凭据').click();
  for(const [name,val] of Object.entries({id:'TEST-API',name:'Sample',urlPrefix:'https://example.com/admin/',key:'X-Check'})) await root.locator(`[name=${name}]`).fill(val);
  await root.locator('[data-sensitive]').fill('fixture-raw');await button(page,'保存').click();
  await expect(root.getByRole('alert')).toContainText('标志已存在');expect(await counter(page,'writes')).toBe(0);
  await root.locator('[name=id]').fill('unique'); await update(page,{hold:true}); await button(page,'保存').click();
  await expect(button(page,'正在保存…')).toBeDisabled(); await page.keyboard.press('Escape'); await expect(root.locator('form')).toBeVisible();
  await page.evaluate(()=>Reflect.get(window,'credentialFixture').release()); await expect(root.locator('[data-credential]')).toHaveCount(5);
  expect(await counter(page,'exact')).toBe(true);expect(await counter(page,'writes')).toBe(1);
  await button(page,'清空本项目凭据').click(); await button(page,'取消').click();await expect(root.locator('[data-credential]')).toHaveCount(5);
  await button(page,'清空本项目凭据').click(); await button(page,'确认').click(); await expect(root).toContainText('还没有凭据');
  expect(await counter(page,'writes')).toBe(2);expect(errors).toEqual([]);
});

test('credentials: P11 failed and uncertain saves, P12 clear previous credentials', async ({page}) => {
  const errors = await desktop(page);
  await trigger(page).click();
  const root = panel(page), field = root.locator('[data-sensitive]');
  await root.locator('[data-credential-action="edit:test-api"]').click();
  await field.fill('fixture-raw');
  await update(page,{saveFault:'storageFull'}); await button(page,'保存').click();
  await expect(root.getByRole('alert')).toContainText('磁盘空间不足'); await expect(field).toHaveValue('fixture-raw');
  await update(page,{saveFault:'durabilityUncertain'}); await button(page,'保存').click();
  await expect(root.getByRole('alert')).toContainText('保存结果未确认');
  await expect(field).toHaveValue(''); await expect(button(page,'保存')).toBeDisabled();
  await button(page,'取消').click(); await button(page,'放弃修改').click();
  await expect(root.locator('[data-credential]')).toHaveCount(4); expect(await counter(page,'writes')).toBe(0);
  await update(page,{recovery:'restoreRequired'}); await refresh(page);
  await expect(root).toContainText('恢复前无法使用'); await button(page,'清空本项目凭据').click();
  await expect(root.getByRole('alertdialog')).toContainText('全部 4 条');
  await page.evaluate(()=>window.dispatchEvent(new Event('focus')));
  await button(page,'确认').click(); await expect(root).toContainText('还没有凭据');
  expect(await counter(page,'writes')).toBe(1); expect(errors).toEqual([]);
});

for (const language of ['zh-cn','de'] as const) test(`F10: picking a detached project asks before restore or clear, ${language}`, async ({page},info)=>{
  const errors=await desktop(page,language,'largest'), t=translator(language);
  const open=page.locator('.sidebar').getByRole('button',{name:t('打开项目'),exact:true});
  await open.click(); await expect(open).toBeEnabled(); await expect(panel(page)).toHaveCount(0);
  expect(await counter(page,'reads')).toBe(0);
  await page.locator('[data-project="/demo/other"] [data-area=main]').click();
  await update(page,{recovery:'restoreRequired'}); await open.click();
  const root=panel(page);
  await expect(root).toContainText(t('发现以前的 {count} 条凭据，恢复前无法使用。',{count:4}));
  await expect(root).toContainText('Credential fixture'); await fits(root);
  await button(page,t('恢复凭据')).hover(); await page.screenshot({path:info.outputPath('detached.png')});
  await page.emulateMedia({colorScheme:'dark'}); await page.setViewportSize({width:320,height:740});
  await fits(root); await button(page,t('清空本项目凭据')).click();
  await expect(button(page,t('取消'))).toBeFocused(); await fits(root);
  await page.screenshot({path:info.outputPath('detached-narrow.png')}); await page.keyboard.press('Escape');
  await expect(button(page,t('清空本项目凭据'))).toBeFocused(); expect(await counter(page,'writes')).toBe(0);
  await button(page,t('恢复凭据')).click(); await button(page,t('确认')).click();
  await expect(root.locator('[data-credential]')).toHaveCount(4); expect(await counter(page,'writes')).toBe(1);
  expect(errors).toEqual([]);
});

for (const delay of ['delayPicker','delayList']) test(`F10: stale ${delay} cannot prompt in the next project`,async({page})=>{
  const errors=await desktop(page);
  await update(page,{recovery:'restoreRequired',[delay]:true});
  const open=page.locator('.sidebar').getByRole('button',{name:'打开项目',exact:true});
  await open.click(); await page.waitForFunction(()=>!!Reflect.get(window,'credentialFixture').release);
  if (delay==='delayList') {await expect(panel(page)).toContainText('正在读取凭据'); await page.keyboard.press('Escape');}
  const other=page.locator('[data-project="/demo/other"] [data-area=main]'); await other.click();
  await page.evaluate(()=>Reflect.get(window,'credentialFixture').release()); await expect(open).toBeEnabled();
  await expect(other).toHaveAttribute('aria-current','page'); await expect(panel(page)).toHaveCount(0);
  await update(page,{recovery:'',delayList:false}); await trigger(page).click();
  await expect(panel(page)).toContainText('Other project'); await expect(panel(page)).toContainText('还没有凭据');
  expect(await counter(page,'writes')).toBe(0); expect(errors).toEqual([]);
});

test('credentials: P12 detached project and unreadable files require explicit decisions',async({page})=>{
  const errors=await desktop(page);await update(page,{recovery:'restoreRequired'});await trigger(page).click();
  const root=panel(page); await expect(root).toContainText('恢复前无法使用');await expect(root.locator('[data-credential]')).toHaveCount(0);
  await button(page,'恢复凭据').click();await expect(button(page,'取消')).toBeFocused(); await button(page,'取消').click();
  expect(await counter(page,'writes')).toBe(0);await button(page,'恢复凭据').click();await button(page,'确认').click();
  await expect(root.locator('[data-credential]')).toHaveCount(4);
  for(const [reason,message] of [['newer','较新版本'],['foreign','其他项目'],['damaged','已损坏']] as const) {
    await update(page,{recovery:reason}); await refresh(page);
    await expect(root.getByRole('alert')).toContainText(message);await expect(button(page,'新增凭据')).toHaveCount(0);
  }
  await button(page,'清除并重新添加').click();await expect(root).toContainText('改名保留');await button(page,'确认').click();
  await expect(root).toContainText('还没有凭据');expect(await counter(page,'writes')).toBe(2);expect(errors).toEqual([]);
});

for (const language of codes) test(`credentials: ${language} · both themes, long URLs and large controls`, async({page},info)=>{
  test.setTimeout(90000);
  const errors=await desktop(page,language,'largest');const t=translator(language);
  const root=panel(page);const launch=trigger(page);
  await expect(launch).toHaveText(t('项目凭据'));
  const host='subdomain-'.repeat(4)+'abc.'+'very-long-label-'.repeat(3)+'test.example.com';
  const path='/long-path'.repeat(12)+'/';const prefix=`https://${host}:8443${path}`;
  for (const theme of ['light','dark'] as const) {
    await page.emulateMedia({colorScheme:theme}); await expect(page.locator('html')).toHaveAttribute('data-theme',theme);
    for (const width of [1280,460,320]) {
      await page.setViewportSize({width,height:width===1280?860:740});
      await launch.scrollIntoViewIfNeeded();await launch.hover();await expect(launch).toBeInViewport();await launch.click();
      await expect(root.locator('[data-credential]')).toHaveCount(4);await fits(root);await fits(page.locator('.panel-dialog'));
      const domain=root.locator('[name=domain]'); await domain.click(); await expect(root.getByRole('option').first()).toBeInViewport();
      await page.keyboard.press('Escape');await expect(domain).toBeFocused();
      await root.locator('[data-credential-action="edit:test-api"]').click();
      await root.locator('[name=urlPrefix]').fill(prefix);await root.locator('[name=name]').fill('Long credential name '.repeat(5));
      const preview = root.locator('.credential-target bdi');
      await expect(preview).toHaveText(prefix);
      await preview.evaluate(el=>el.scrollIntoView({block:'center'})); await expect(preview).toBeInViewport({ratio:1});
      await fits(root.locator('.credential-target'));await fits(root.locator('form'));await fits(root.locator('.mcp-body'));
      await expect(root.locator('[type=submit]')).toBeInViewport();
      if(language==='de' && theme==='dark') await page.locator('.panel-dialog').screenshot({path:info.outputPath(`long-${width}.png`)});
      await root.locator('[name=key]').focus(); await page.keyboard.press('Escape');await expect(root.getByRole('alertdialog')).toBeVisible();
      await button(page,t('放弃修改')).click();await expect(root.locator('[data-credential-action="edit:test-api"]')).toBeFocused();
      await page.keyboard.press('Escape');await expect(root).toHaveCount(0);
      await settings(page); await category(page,'credentials').click();await expect(root.locator('[data-credential]')).toHaveCount(4);
      await fits(page.locator('.settings-content'));await fits(root); await button(page,t('新增凭据')).click();
      await pick(page,'inject','body');await pick(page,'format','text');await root.locator('[data-sensitive]').fill('line 1\nline 2');
      await fits(root);await fits(root.locator('.mcp-body'));await fits(page.locator('.settings-content'));
      if(language==='fr' && theme==='light') await page.locator('.settings-dialog').screenshot({path:info.outputPath(`settings-${width}.png`)});
      await button(page,t('取消')).click();await button(page,t('放弃修改')).click();await expect(root.locator('form')).toHaveCount(0);
      await page.locator('.settings-close').click(); await expect(root).toHaveCount(0);
      if(await page.locator('.drawer-shade').count()) await page.locator('.drawer-shade').click({position:{x:width-2,y:100}});
    }
  }
  expect(errors).toEqual([]);
});
