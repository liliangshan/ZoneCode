import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { useText } from '../i18n/context';
import type { Label } from '../i18n';
import { Icon } from '../shell/Icon';
import type { Target, Execution } from '../shell/projects';
import { CredentialEditor } from './CredentialEditor';
import { jsonPosition, problem, watchCredentials, type Fields, type Save } from './credentials';
import type { Leave } from './McpEditor';
import { useVaultBlocked, VaultNotice } from './VaultNotice';
import './mcp.css';
import './credentials.css';

type Request = {
  requestId: string; owner: Execution; queueId: string; contextGeneration: number;
  fields: Fields; revision: string; expiresAt: number;
};
type Snapshot = {view: string; pending: Request | null; otherPending: boolean};
type Props = { target: Target; project: string; navigation: Promise<void>; blocked: boolean; switchArea: () => void;
  queueId:string; generation:number; contextGeneration:number };

/** The main shell is the sole owner of the form. Never pass a draft to the chat bridge. */
export function CredentialRequest({target,project,navigation,blocked,switchArea,queueId,generation,contextGeneration}: Props) {
  const t = useText();
  const {projectId,chatArea} = target;
  const [snapshot,setSnapshot] = useState<Snapshot>();
  const [later,setLater] = useState('');
  const [notice,setNotice] = useState<Label>();
  const [refresh,setRefresh] = useState(0);
  const saving = useRef(false);
  const request = snapshot?.pending;
  const other = t(chatArea==='main' ? '并行任务区' : '主工作区');
  useEffect(()=>{
    let live = true, loading = false, queued = false;
    async function load() {
      if (saving.current || !live) return;
      if (loading) { queued = true; return; }
      loading = true;
      try {
        await navigation;
        if (!live) return;
        const next = await invoke<Snapshot>('credential_pending',{projectId,chatArea,queueId,generation,contextGeneration});
        if (!live || saving.current) return;
        const pending = next?.pending;
        if (!next?.view || (pending && (pending.owner.projectId !== projectId || pending.owner.chatArea !== chatArea ||
          pending.queueId !== queueId || pending.contextGeneration !== contextGeneration || pending.owner.generation !== generation ||
          !pending.requestId || !pending.revision || !Number.isFinite(pending.expiresAt)))) { setSnapshot(undefined); return; }
        setSnapshot(prev=>prev?.view===next.view && prev.pending?.requestId===pending?.requestId && prev.otherPending===next.otherPending ? prev : next);
      } catch {
        if (live && !saving.current) setSnapshot(undefined);
      } finally {
        loading=false;
        if (queued && live) { queued=false; void load(); }
      }
    }
    const watch = watchCredentials(event=>{
      if (event.type === 'credentials/changed' && event.projectId !== projectId) return;
      void load();
    });
    void watch.ready.then(load);
    const timer = window.setInterval(load,2500);
    window.addEventListener('focus',load);
    return ()=>{ live=false; watch.stop(); window.clearInterval(timer); window.removeEventListener('focus',load); };
  },[projectId,chatArea,queueId,generation,contextGeneration,navigation,refresh]);
  useEffect(()=>{
    if (!request || request.expiresAt<=Date.now()) return;
    const timer = window.setTimeout(()=>{
      if (!saving.current) { setSnapshot(undefined); setNotice('填写申请已过期。'); setRefresh(n=>n+1); }
    },Math.max(0,request.expiresAt-Date.now()));
    return ()=>window.clearTimeout(timer);
  },[request]);
  const active = request && request.expiresAt > Date.now();
  const defer = () => { if (request) setLater(request.requestId); };
  const otherButton = snapshot?.otherPending && <button type="button" onClick={switchArea}>{t('{area}有待填写的凭据',{area:other})}</button>;
  if (blocked) return null;
  if (snapshot && request && active && request.requestId!==later) return <FillDialog key={`${snapshot.view}:${request.requestId}`}
    request={request} project={project} view={snapshot.view} saving={saving} defer={defer}
    other={snapshot.otherPending ? other : undefined} done={reason=>{
      setSnapshot(undefined); setNotice(reason); setLater(''); setRefresh(n=>n+1);
    }} />;
  if (!active && !otherButton && !notice) return null;
  return <div className="credential-pending settings-actions" role="status">
    {notice && <><span>{t(notice)}</span><button aria-label={t('关闭')} onClick={()=>setNotice(undefined)}><Icon name="close" size={14}/></button></>}
    {active && <button className="filled" onClick={()=>setLater('')}>{t('填写项目凭据')}</button>}
    {otherButton}
  </div>;
}

function FillDialog({request,project,view,saving,defer,other,done}: {
  request:Request; project:string; view:string; saving:{current:boolean}; defer:()=>void; other?:string; done:(notice?:Label)=>void;
}) {
  const t = useText();
  const dialog = useRef<HTMLDialogElement>(null);
  const leave = useRef<Leave|null>(null);
  const [busy,setBusy] = useState(false);
  const [error,setError] = useState<Label>();
  const locked = useVaultBlocked();
  const area = t(request.owner.chatArea==='main' ? '主工作区' : '并行任务区');
  useLayoutEffect(()=>{
    const node = dialog.current!;
    node.showModal();
    node.querySelector<HTMLInputElement>('[name=urlPrefix]')?.focus();
    const hide = () => { const field = node.querySelector<HTMLInputElement | HTMLTextAreaElement>('[data-sensitive]'); if (field) field.value=''; };
    window.addEventListener('pagehide',hide);
    return ()=>{ hide(); node.close(); window.removeEventListener('pagehide',hide); };
  },[]);

  async function resolve(action?:Save) {
    if (saving.current || (action && action.kind!=='create')) return;
    if (Date.now()>=request.expiresAt) { done('填写申请已过期。'); return; }
    saving.current=true; setBusy(true); setError(undefined);
    try {
      const {projectId,chatArea} = request.owner;
      const decision = action ? {kind:'save',fields:action.fields,value:action.value} : {kind:'cancel'};
      const result = await invoke<void>('credential_resolve',{projectId,chatArea,view,requestId:request.requestId,revision:request.revision,decision});
      if (result != null) done('保存结果未确认，请重新加载并核对。');
      else done();
    } catch (reason) {
      const at = jsonPosition(reason);
      if (at) return at;
      if (reason==='requestExpired' || reason==='missing') done('填写申请已过期。');
      else if (reason==='deliveryFailed') done('填写结果未送达，请先核对项目凭据。');
      else if (reason==='scopeMismatch' || reason==='durabilityUncertain' || reason==='staleRevision' || reason==='unavailable') done(problem(reason));
      else setError(problem(reason));
    } finally { saving.current=false; setBusy(false); }
  }
  const cancel = () => { void resolve(); };
  function dismiss(next:()=>void) { if (!saving.current && (!leave.current || leave.current(next))) next(); }
  return <dialog className="panel-dialog credential-request" ref={dialog} aria-labelledby="credential-request-title"
    onCancel={e=>{e.preventDefault();dismiss(cancel);}} onClick={e=>{if(e.target===dialog.current) dismiss(cancel);}}>
    <div className="dialog-content">
      <div className="dialog-top"><h2 id="credential-request-title">{t('填写项目凭据')}</h2>
        <button className="icon-button" disabled={busy} aria-label={t('关闭')} onClick={()=>dismiss(cancel)}><Icon name="close"/></button></div>
      <section className="mcp-panel credential-panel">
        <div className="credential-request-area"><span>{area}</span>{other && <span>{t('{area}有待填写的凭据',{area:other})}</span>}
          <button disabled={busy} onClick={()=>dismiss(defer)}>{t('稍后填写')}</button></div>
        <VaultNotice refresh={error}/>
        {locked ? <div className="settings-actions"><button onClick={cancel} disabled={busy}>{t('取消')}</button></div> :
          <CredentialEditor project={project} prefill={request.fields} guard={next=>{leave.current=next;}}
            busy={busy} error={error} close={cancel} save={resolve}/>}
      </section>
    </div>
  </dialog>;
}
