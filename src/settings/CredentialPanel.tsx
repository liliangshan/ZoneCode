import { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react';
import { useText } from '../i18n/context';
import type { Label } from '../i18n';
import { Dropdown } from '../shell/Dropdown';
import { Icon } from '../shell/Icon';
import { VaultNotice, useVaultBlocked } from './VaultNotice';
import type { Guard } from './McpPanel';
import { CredentialEditor } from './CredentialEditor';
import { commit, fetchCredentials, jsonPosition, problem, reason, watchCredentials, type Change, type JsonPosition, type Ready, type Row, type View } from './credentials';
import './mcp.css';
import './credentials.css';

type Editor = { base: Ready; row?: Row; blocked?: Label };
type Confirmation = { text: string; change: Exclude<Change, {command: 'credential_save'}>; base: View };
type Props = { projectId: string; project: string; navigation?: Promise<void>; guard?: Guard };

/** Both entry points mount this project-keyed panel. Never rebase an open form onto a newer revision. */
export function CredentialPanel({ projectId, project, guard, navigation }: Props) {
  const t = useText();
  const locked = useVaultBlocked();
  const [view, setView] = useState<View>();
  const [editor, setEditor] = useState<Editor>();
  const [confirm, setConfirm] = useState<Confirmation>();
  const [error, setError] = useState<Label>();
  const [notice, setNotice] = useState('');
  const [busy, setBusy] = useState(false);
  const [domain, setDomain] = useState('');
  const [source, setSource] = useState('');
  const [search, setSearch] = useState('');
  const root = useRef<HTMLElement>(null);
  const generation = useRef(0);
  const writing = useRef(false);
  const refresh = useRef(false);
  const launch = useRef('');
  const reload = useCallback(async (clear = false) => {
    if (writing.current) { refresh.current = true; return; }
    const seq = ++generation.current;
    if (clear) { setError(undefined); setView(undefined); }
    try {
      const next = await fetchCredentials(projectId);
      if (seq === generation.current) {
        setView(next);
        setConfirm(current => current?.base.state === next.state && current.base.revision === next.revision &&
          current.base.scope.view === next.scope.view ? current : undefined);
      }
    } catch (e) {
      if (seq === generation.current) {
        setView(undefined); setError(problem(e)); setConfirm(undefined);
        setEditor(current => current && { ...current, blocked: current.blocked ?? problem(e) });
      }
    }
  }, [projectId]);
  useEffect(() => {
    if (locked) { setEditor(undefined); setView(undefined); setConfirm(undefined); return; }
    let live = true;
    const watch = watchCredentials(event => {
      if (event.type === 'credentials/reload' || (event.type === 'credentials/changed' && event.projectId === projectId)) void reload();
    });
    void Promise.all([navigation, watch.ready]).then(() => { if (live) void reload(true); });
    const focus = () => { if (live) void reload(); };
    window.addEventListener('focus', focus);
    return () => { live = false; generation.current++; watch.stop(); window.removeEventListener('focus', focus); };
  }, [locked, navigation, projectId, reload]);

  const list = view?.state === 'ready' ? view : undefined;
  const counts = new Map<string, number>();
  for (const row of list?.rows ?? []) counts.set(row.domain, (counts.get(row.domain) ?? 0) + 1);
  const selected = domain && counts.has(domain) ? domain : '';
  const query = search.trim().toLowerCase();
  const rows = list?.rows.filter(row => (!selected || row.domain === selected) && (!source || source === row.source) &&
    [row.id, row.name, row.description].some(s => s.toLowerCase().includes(query))) ?? [];
  useEffect(() => {
    if (list && domain && !selected) { setDomain(''); setNotice(t('该域名已无凭据，已显示全部域名。')); }
  }, [list, domain, selected, t]);
  useLayoutEffect(() => {
    if (editor) return;
    guard?.(() => {
      if (busy) return false;
      if (confirm) { setConfirm(undefined); return false; }
      return true;
    });
    return () => guard?.(null);
  }, [editor, busy, confirm, guard]);
  useLayoutEffect(() => {
    if (editor || busy || !root.current) return;
    if (confirm) { root.current.querySelector<HTMLButtonElement>('[role=alertdialog] button')?.focus(); return; }
    if (!launch.current) return;
    const buttons = Array.from(root.current.querySelectorAll<HTMLElement>('[data-credential-action]'));
    (buttons.find(b => b.dataset.credentialAction === launch.current) ?? buttons[0])?.focus();
    launch.current = '';
  }, [editor, confirm, busy, view]);

  function open(base: Ready, row?: Row) {
    launch.current = row ? `edit:${row.id}` : 'add';
    setError(undefined); setNotice(''); setEditor({ base, row });
  }
  function ask(base: View, text: string, key: string, change: Confirmation['change']) {
    launch.current = key;
    setError(undefined); setNotice(''); setConfirm({ base, text, change });
  }
  async function write(base: View, change: Change): Promise<JsonPosition | undefined> {
    if (writing.current) return;
    writing.current = true; setBusy(true); setError(undefined); setNotice('');
    const seq = ++generation.current;
    try {
      const next = await commit(base, change);
      if (seq !== generation.current) return;
      setView(next); setEditor(undefined); setConfirm(undefined);
      if (change.command === 'credential_save') launch.current = `edit:${change.action.fields.id}`;
      if (next.affected) setNotice(t('另有 {count} 条自动凭据失效。', { count: next.affected }));
      else if (change.command === 'credential_save' && change.action.kind === 'replace' && editor?.row?.source === 'automatic') {
        setNotice(t('已改为由你管理，AI 不再自动更新。'));
      } else if (change.command !== 'credential_switch') setNotice(t('项目凭据已更新。'));
    } catch (e) {
      if (seq !== generation.current) return;
      const at = change.command === 'credential_save' && jsonPosition(e);
      if (at) return at;
      setConfirm(undefined); setError(problem(e));
      if (typeof e === 'string' && ['staleRevision', 'scopeMismatch', 'durabilityUncertain', 'missing', 'locked', 'restoreRequired'].includes(e)) {
        // A read after an uncertain write is not permission to submit that form again.
        setEditor(current => current && { ...current, blocked: problem(e) });
        refresh.current = true;
      }
    } finally {
      writing.current = false; setBusy(false);
      if (refresh.current && seq === generation.current) { refresh.current = false; void reload(); }
    }
  }
  const add = list && <button data-credential-action="add" disabled={busy} onClick={() => open(list)}><Icon name="plus" size={15}/>{t('新增凭据')}</button>;
  const stale = editor?.blocked ?? (editor && (!list || editor.base.revision !== list.revision || editor.base.scope.view !== list.scope.view)
    ? '凭据已更改，请重新加载后再编辑。' : undefined);
  const disabled = busy || !!confirm;
  return <section className="mcp-panel credential-panel" ref={root} aria-label={t('项目凭据')} aria-busy={busy}
    onKeyDown={e => { if (e.key === 'Escape' && confirm) { e.preventDefault(); e.stopPropagation(); setConfirm(undefined); } }}>
    <VaultNotice refresh={error} />
    {!locked && (editor ? <CredentialEditor original={editor.row} project={project} busy={busy} stale={stale} error={error} guard={guard}
      close={() => { setEditor(undefined); setError(undefined); void reload(); }} save={action => write(editor.base, {command:'credential_save', action})} /> : <>
      <div className="provider-heading"><span className="mcp-scope" title={project}><Icon name="folder" size={14}/><span className="truncate">{project}</span></span>
        {list && !!list.rows.length && !confirm && <div className="settings-actions">{add}</div>}
      </div>
      {!view && !error && <output role="status">{t('正在读取凭据…')}</output>}
      {error && <div className="mcp-trouble"><p role="alert">{t(error)}</p><div className="settings-actions">
        <button disabled={busy} onClick={() => void reload(true)}>{t('重试')}</button></div></div>}
      {notice && <output role="status">{notice}</output>}
      {confirm && <div className="mcp-question credential-confirm" role="alertdialog" aria-label={confirm.text}>
        <strong>{confirm.text}</strong><div className="settings-actions">
          <button disabled={busy} onClick={() => setConfirm(undefined)}>{t('取消')}</button>
          <button disabled={busy} className="catalog-danger" onClick={() => void write(confirm.base, confirm.change)}>{t('确认')}</button>
        </div></div>}
      {view?.state === 'recovery' && !confirm && <div className="mcp-trouble">
        {view.reason === 'restoreRequired' ? <><p role="status">{t('发现以前的 {count} 条凭据，恢复前无法使用。', {count:view.count ?? 0})}</p>
          <div className="settings-actions"><button className="catalog-danger" data-credential-action="clear" disabled={busy}
            onClick={() => ask(view, t('清空「{project}」的全部 {count} 条凭据？', {project, count:view.count ?? 0}), 'clear', {command:'credential_restore',action:'clear'})}>{t('清空本项目凭据')}</button>
            <button data-credential-action="restore" className="filled" disabled={busy} onClick={() => ask(view, t('恢复「{project}」的凭据？', {project}), 'restore', {command:'credential_restore',action:'restore'})}>{t('恢复凭据')}</button></div></> :
          <><p role="alert">{t(problem(view.reason))}</p><div className="settings-actions"><button disabled={busy} onClick={() => void reload(true)}>{t('重试')}</button>
            <button disabled={busy} data-credential-action="reset" onClick={() => ask(view, t('原文件将改名保留，需要重新添加凭据。'), 'reset', {command:'credential_restore',action:'setAside'})}>{t('清除并重新添加')}</button></div></>}
      </div>}
      {list && (!list.rows.length ? <div className="provider-empty"><Icon name="shield" size={23}/><strong>{t('还没有凭据')}</strong>
        <p>{t('凭据只在本机当前项目使用，不包含在配置备份中。')}</p><div className="settings-actions">{add}</div></div> : <>
        <div className="credential-filters">
          <Dropdown<string> name="domain" hideLabel label={t('域名')} value={selected} disabled={disabled} onChange={setDomain}
            options={[{ value:'', label:t('全部域名（{count}）', {count:list.rows.length}) }, ...[...counts.keys()].sort().map(value => ({value, label:`${value} (${counts.get(value)})`}))]} />
          <Dropdown<string> name="source" hideLabel label={t('凭据来源')} value={source} disabled={disabled} onChange={setSource}
            options={[{value:'', label:t('全部来源')},{value:'user',label:t('用户')},{value:'automatic',label:t('自动')}]} />
          <label className="credential-search"><Icon name="search" size={15}/><input type="search" aria-label={t('搜索凭据')} placeholder={t('搜索凭据')} autoComplete="off" spellCheck={false} value={search} disabled={disabled} onChange={e => setSearch(e.target.value)} /></label>
        </div>
        {rows.length ? <div className="provider-list mcp-list">{rows.map(row => <div className="mcp-item" key={row.id} data-credential={row.id}>
          <div className="mcp-row" data-disabled={!row.enabled || row.sourceRevoked || undefined}>
            <button className="provider-row" data-credential-action={`edit:${row.id}`} disabled={disabled} aria-label={`${t('编辑')} ${row.name} (${row.id})`} onClick={() => open(list,row)}>
              <span className="credential-info"><span className="provider-label"><span className="truncate" title={row.name}>{row.name}</span><small>{t(row.source === 'user' ? '用户' : '自动')}</small></span>
                <span className="truncate" title={row.urlPrefix} dir="ltr">{row.urlPrefix}</span>
                <span className="truncate" title={row.id}>{row.id} · {row.inject === 'header' ? `Header · ${row.key}` : 'Body'}</span>
                {row.sourceRevoked && <span className="credential-revoked">{t(reason(row))}</span>}
              </span><Icon name="chevron" size={14}/>
            </button>
            <button className="settings-switch" role="switch" aria-label={t('启用 {name}', {name:row.name})} aria-checked={row.enabled && !row.sourceRevoked} disabled={disabled || row.sourceRevoked}
              onClick={() => { launch.current = `switch:${row.id}`; void write(list, {command:'credential_switch', action:{id:row.id,enabled:!row.enabled}}); }} data-credential-action={`switch:${row.id}`} />
            <button className="icon-button credential-remove" data-credential-action={`remove:${row.id}`} aria-label={`${t('删除')} ${row.name} (${row.id})`} title={t('删除')} disabled={disabled}
              onClick={() => ask(list, t('删除凭据「{name}」？', {name:`${row.name} (${row.id})`}), `remove:${row.id}`, {command:'credential_remove',action:{id:row.id}})}><Icon name="remove" size={15}/></button>
          </div>
        </div>)}</div> : <div className="provider-empty"><strong>{t('没有匹配的凭据。')}</strong><div className="settings-actions">
          <button disabled={disabled} onClick={() => { setDomain(''); setSource(''); setSearch(''); root.current?.querySelector('input')?.focus(); }}>{t('清除筛选')}</button></div></div>}
        <div className="settings-actions credential-total"><output>{t('显示 {count} / {total} 条', {count:rows.length,total:list.rows.length})}</output>
          <button data-credential-action="clear" disabled={disabled} className="catalog-danger" onClick={() => ask(list, t('清空「{project}」的全部 {count} 条凭据？', {project,count:list.rows.length}), 'clear', {command:'credential_clear',action:{confirmedCount:list.rows.length}})}>{t('清空本项目凭据')}</button>
        </div></>)}
    </>)}
  </section>;
}
