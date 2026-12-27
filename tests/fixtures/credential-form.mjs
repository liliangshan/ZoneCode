// Optional joint probe. Synthetic inputs and the decision travel only over inherited pipes.
import { createServer } from 'vite';
import { chromium, webkit } from 'playwright';
import { fileURLToPath } from 'node:url';
import { readFileSync } from 'node:fs';

const { pending, marker } = JSON.parse(readFileSync(0, 'utf8'));
const root = fileURLToPath(new URL('../../',import.meta.url));
const server = await createServer({root,logLevel:'silent',server:{host:'127.0.0.1',port:17578,strictPort:true}});
let browser;
try {
  await server.listen();
  browser = await ({chromium,webkit})[process.argv[2]].launch();
  const page = await browser.newPage({locale:'zh-CN'});
  const origin = 'http://127.0.0.1:17578';
  await page.route('**/*',route => new URL(route.request().url()).origin===origin ? route.continue() : route.abort());
  let answer;
  await page.exposeBinding('captureDecision',({frame},args)=>{
    if (frame!==page.mainFrame() || answer) throw new Error('Unexpected form submitter');
    answer=args;
  });
  await page.addInitScript(form=>{
    if(window!==top) return;
    const {projectId,chatArea,generation}=form.owner;
    const states=[{projectId,chatArea,generation,conversationId:form.queueId,contextGeneration:form.contextGeneration,
      status:'idle',executionReady:true,pid:1,cwd:'/fixture',queueVersion:1}];
    let resolved=false;
    Object.assign(window,{isTauri:true,__TAURI_INTERNALS__:{
      transformCallback:()=>1,unregisterCallback:()=>{},async invoke(cmd,args){
        if(cmd==='list_projects') return {vault:'ready',setup:{finished:true},lastWorkspace:{projectId,chatArea},
          projects:[{projectId,displayName:'Form fixture',path:'/fixture',state:'open',runtimes:states}]};
        if(cmd==='runtime_states')return states;
        if(cmd==='load_preferences')return {language:'zh-cn',size:'normal',theme:'system',uiFont:'system',chatFont:'inherit'};
        if(cmd==='list_providers')return [];
        if(cmd==='credential_vault')return 'ready';
        if(cmd==='credential_pending') return {view:'form-view',pending:resolved?null:form,otherPending:false};
        if(cmd==='credential_resolve') {resolved=true; await window.captureDecision(args);return;}
        if(cmd==='load_area')return {...args,state:'open',messages:[],selection:{normal:null,taskFlow:null,compaction:null},
          policy:{reasoningEffort:'auto',autoCompact:false,permissionMode:'acceptEdits'},draft:{text:'',attachments:[]},
          queue:{queueId:form.queueId,version:1,paused:null,items:[]}};
        return null;
      }
    }});
  },pending);
  await page.goto(origin);
  const form=page.locator('.credential-request');
  await form.waitFor({timeout:12000});
  if(await form.locator('[data-sensitive]').inputValue()!=='' || await form.locator('[name=id]').inputValue()!==pending.fields.id) throw new Error();
  await form.locator('[name=id]').fill('user-chosen');
  const prefix = new URL(pending.fields.urlPrefix);
  if (prefix.hostname !== '127.0.0.1') await form.locator('[name=urlPrefix]').fill('https://example.invalid/edited/');
  await form.locator('[data-sensitive]').fill(marker);
  await form.locator('[type=submit]').click();
  await form.waitFor({state:'detached',timeout:5000});
  if(!answer || answer.view!=='form-view') throw new Error();
  process.stdout.write(JSON.stringify(answer));
} catch {
  console.error('Credential form probe failed. No form data retained.');
  process.exitCode=1;
} finally {
  await browser?.close();
  await server.close();
}
