import { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { useText } from '../i18n/context';
import type { Label } from '../i18n';
import { Icon } from '../shell/Icon';
import { Dropdown } from '../shell/Dropdown';
import { McpImport } from './McpImport';
import { McpEditor, Trouble, type Leave, type Original } from './McpEditor';
import { VaultNotice, useVaultBlocked } from './VaultNotice';
import { areas, explain, failure, phases, runTest, searched, steps, templates, type Area, type Detail, type Failure, type Instance, type Status, type Kind, type Service, type Services, type Step } from './mcpServices';
import './mcp.css';

type View = { page: 'list' } | { page: 'import' } | { page: 'add' } | { page: 'edit'; original: Original } | { page: 'detail'; label: string };
export type Guard = (leave: Leave | null) => void;
const preset = (name: string | null): Kind => name && Object.hasOwn(templates, name) ? name as Kind : 'custom';

/** Tools of one workspace. Reading the list starts nothing; only a save or a new test runs a program. */
export function McpPanel({ projectId, project, guard }: { projectId: string; project: string; guard?: Guard }) {
  const t = useText();
  const blocked = useVaultBlocked();
  const [list, setList] = useState<Services>();
  const [fault, setFault] = useState<Failure>();
  const [view, setView] = useState<View>({ page: 'list' });
  const [notice, setNotice] = useState('');
  const [confirming, setConfirming] = useState(false);
  const root = useRef<HTMLElement>(null);
  const alive = useRef(true);
  const leave = useRef<Leave | null>(null);
  const launcher = useRef('');
  const hold = useCallback<Guard>(next => { leave.current = next; guard?.(next); }, [guard]);

  const load = useCallback(async () => {
    try {
      const next = await invoke<Services>('mcp_service_list', { projectId });
      if (!alive.current) return;
      setList(next); setFault(undefined);
      return next;
    } catch (reason) {
      if (alive.current) { setList(undefined); setFault(failure(reason)); }
    }
  }, [projectId]);
  useEffect(() => { alive.current = true; return () => { alive.current = false; }; }, []);
  // Unlocking the vault makes the list readable without reopening the dialog.
  useEffect(() => { void load(); }, [load, blocked]);
  useLayoutEffect(() => {
    const pane = root.current!;
    pane.closest('dialog, .settings-content')?.scrollTo(0, 0);
    if (view.page === 'list') {
      if (!launcher.current) return;
      (pane.querySelector<HTMLElement>(`[data-launch="${launcher.current}"]`) ?? pane.querySelector<HTMLElement>('[data-launch]'))?.focus();
    } else (pane.querySelector<HTMLElement>('.mcp-editor .dropdown-trigger:not(:disabled), .mcp-editor textarea') ?? pane.querySelector('button'))?.focus();
  }, [view]);

  const [status, setStatus] = useState<Status>();
  const statusRequest = useRef(0);
  const check = useCallback(async () => {
    const request = ++statusRequest.current;
    const next = await invoke<Status | null>('mcp_service_status', { projectId }).catch(() => null);
    if (!alive.current || request !== statusRequest.current) return;
    setStatus(next ?? { instances: [], lost: [], receiptsUnavailable: true });
    window.dispatchEvent(new CustomEvent('zonecode:mcp-lost', { detail: {
      projectId, count: next?.lost.length ?? 0, unavailable: !next || !!next.receiptsUnavailable,
    } }));
  }, [projectId]);
  // Native HTTP receipts do not depend on a readable third-party service catalog.
  const listed = view.page === 'list';
  useEffect(() => {
    if (!listed) return;
    void check();
    const timer = window.setInterval(() => { if (!document.hidden) void check(); }, 2000);
    return () => window.clearInterval(timer);
  }, [listed, check]);

  async function settle(id: string, applied: boolean) {
    setNotice('');
    try { await invoke('mcp_call_check', { projectId, id, applied }); }
    catch (reason) { if (alive.current) setNotice(explain(t, failure(reason))); }
    await check();
  }

  function open(next: View, from: string) { launcher.current = from; setNotice(''); setView(next); }
  function back() {
    const go = () => {
      setView(view.page === 'edit' ? { page: 'detail', label: view.original.label } : { page: 'list' });
      void load(); // Another window may have saved while this page was open.
    };
    if (!leave.current || leave.current(go)) go();
  }
  async function saved(label: string) {
    launcher.current = label;
    const next = await load();
    if (!alive.current) return;
    const row = next?.rows.find(item => item.label === label);
    setNotice(t('已保存 {name}，共 {count} 个工具。', { name: label, count: row?.tools ?? 0 }));
    setView({ page: 'list' });
  }
  /** Every change names the list it was made from, so another window is never overwritten. */
  async function toggle(row: Service) {
    if (!list) return;
    setNotice('');
    try {
      await invoke('mcp_service_switch', { projectId, revision: list.revision, label: row.label, enabled: !row.enabled, tool: null });
      await load();
    } catch (reason) { await load(); if (alive.current) setNotice(explain(t, failure(reason), list.usage)); }
  }
  async function reset() {
    try { await invoke('mcp_service_reset', { projectId }); } catch { /* The reload shows the current state. */ }
    if (alive.current) setConfirming(false);
    await load();
  }
  const row = view.page === 'detail' ? list?.rows.find(r => r.label === view.label) : undefined;
  const title: Label = view.page === 'import' ? '导入项目工具' : view.page === 'add' ? '添加工具' : '编辑工具';
  const importButton = <button data-launch="project:import" onClick={() => open({page:'import'}, 'project:import')}>
    <Icon name="download" size={15}/>{t('导入')}</button>;
  return <section className="mcp-panel" ref={root} aria-label={t('MCP 工具')} onKeyDown={event => {
    if (view.page !== 'list' && event.key === 'Escape' && !event.nativeEvent.isComposing) { event.preventDefault(); event.stopPropagation(); back(); }
  }}>
    <VaultNotice refresh={view.page} />
    <div className="provider-heading">
      {view.page === 'list' ? <><span className="mcp-scope" title={project}><Icon name="folder" size={14} /><span className="truncate">{project}</span></span>
        {list && !!list.rows.length && <div className="settings-actions">{importButton}<button data-launch="add" onClick={() => open({ page: 'add' }, 'add')}><Icon name="plus" size={15} />{t('添加工具')}</button></div>}</> :
        <h3><button className="icon-button go-back" aria-label={t(view.page === 'edit' ? '返回' : '返回工具列表')} onClick={back}><Icon name="chevron" /></button>
          <span className="truncate">{view.page === 'detail' ? view.label : t(title)}</span></h3>}
    </div>
    {view.page === 'list' && <>
      {!list && !fault && <output role="status">{t('正在读取工具…')}</output>}
      {fault && <div className="mcp-trouble"><p role="alert">{explain(t, fault)}</p>
        {['damaged', 'newer', 'foreign'].includes(fault.code) && (confirming ? <div className="mcp-question" role="alertdialog" aria-label={t('清除并重新添加')}>
          <strong>{t('清除后需要重新添加所有工具。无法读取的文件会改名保留。')}</strong>
          <div className="settings-actions"><button autoFocus onClick={() => setConfirming(false)}>{t('取消')}</button><button className="catalog-danger" onClick={() => void reset()}>{t('清除并重新添加')}</button></div></div> :
          <div className="settings-actions"><button onClick={() => setConfirming(true)}>{t('清除并重新添加')}</button></div>)}</div>}
      {notice && <output role="status">{notice}</output>}
      {status?.receiptsUnavailable && <div className="mcp-trouble">
        <p role="alert">{t('无法读取项目请求回执。原记录已保留。请检查文件和访问权限后重试，不要重复发送请求。')}</p>
        <div className="settings-actions"><button onClick={() => void check()}>{t('重试')}</button></div>
      </div>}
      {!!status?.lost.length && <section className="mcp-question mcp-lost" aria-label={t('待核对的调用')}>
        <strong>{status.lost.some(call => call.credential) ? t('请先核对以下调用的实际结果。确认不会重新发送请求。') : t('{count} 次调用已发出，但没有得到结果。请先核对实际状态，再选择是否已生效。', { count: status.lost.length })}</strong>
        <ul>{status.lost.map(call => <li key={call.id}><span><b>{call.service} · {call.tool}</b><small>{call.credential
          ? `${t(areas[call.credential.area])} · ${call.credential.execution.slice(0,8)} · ${t(call.credential.stage === 'withheld' ? '已收到响应，内容已隐藏' : call.credential.stage === 'undelivered' ? '已收到响应，结果未送达' : '结果未知，先核对')}`
          : new Date(call.at * 1000).toLocaleString()}</small></span>
          <span className="settings-actions"><button aria-label={`${t('已生效')} ${call.service} · ${call.tool}`} onClick={() => void settle(call.id, true)}>{t('已生效')}</button>
            <button aria-label={`${t('未生效')} ${call.service} · ${call.tool}`} onClick={() => void settle(call.id, false)}>{t('未生效')}</button></span></li>)}</ul>
        {!status.lost.some(call => call.credential) && <p>{t('模型会按你的选择继续。选「未生效」时，它可能会重新调用。')}</p>}
      </section>}
      {list && (list.rows.length ? <div className="provider-list mcp-list">{list.rows.map(item => <div className="mcp-item" key={item.label}><div className="mcp-row" data-disabled={!item.enabled || undefined}>
        <button className="provider-row" data-launch={item.label} title={item.label} onClick={() => open({ page: 'detail', label: item.label }, item.label)}>
          <span className="provider-label"><span className="truncate">{item.label}</span><small>{item.preset && Object.hasOwn(templates, item.preset) ? templates[preset(item.preset) as 'ssh'].title : item.kind === 'http' ? 'HTTP' : item.kind}</small></span>
          <span className="provider-count">{t(!item.ready ? '不可用' : item.enabled ? '已启用' : '已停用')}{item.ready && ` · ${t('{count} 个工具', { count: item.tools })}`}</span><Icon name="chevron" size={14} />
        </button>
        <button className="settings-switch" role="switch" aria-checked={item.enabled} aria-label={t('启用 {name}', { name: item.label })} onClick={() => void toggle(item)} />
      </div><Instances projectId={projectId} rows={status?.instances.filter(r => r.label === item.label) ?? []} reload={check} /></div>)}</div> : <div className="provider-empty"><Icon name="tools" size={23} /><strong>{t('还没有工具')}</strong><p>{t('添加后只在这个工作区有效。')}</p>
        <div className="settings-actions">{importButton}<button data-launch="add" onClick={() => open({ page: 'add' }, 'add')}>{t('添加工具')}</button></div></div>)}
      {list && searched(list.usage) ? <p className="mcp-note">{t('已启用 {count} 个工具，超出每次请求的上限。只有标为常用的 {common} 个直接提供，其余由模型按需检索。', { count: list.usage.tools, common: list.usage.common })}</p> :
        list && !!list.usage.tools && <p className="mcp-note">{t('已启用 {count} 个工具，每次请求约占 {tokens} Token（上限 {limit}）。', { count: list.usage.tools, tokens: list.usage.tokens.toLocaleString(), limit: list.usage.maxTokens.toLocaleString() })}</p>}
    </>}
    {view.page === 'import' && <McpImport projectId={projectId} guard={hold} close={back} />}
    {(view.page === 'add' || view.page === 'edit') && list && <McpEditor projectId={projectId} revision={list.revision} used={list.rows.map(r => r.label)}
      original={view.page === 'edit' ? view.original : undefined} guard={hold} saved={label => void saved(label)} close={back} />}
    {view.page === 'detail' && (row && list ? <ServiceDetail key={row.label} projectId={projectId} list={list} row={row} guard={hold} reload={load}
      edit={original => { setNotice(''); setView({ page: 'edit', original }); }} removed={() => setView({ page: 'list' })} /> : <p role="alert">{explain(t, fault ?? { code: 'missing' })}</p>)}
  </section>;
}

/** Only what exists right now. A service without a line here uses no memory. */
function Instances({ projectId, rows, reload }: { projectId: string; rows: Instance[]; reload: () => Promise<void> }) {
  const t = useText();
  const [asking, setAsking] = useState<Area>();
  const [busy, setBusy] = useState(false);
  const confirming = rows.some(row => row.area === asking && row.phase === 'busy') ? asking : undefined;
  async function close(row: Instance, force: boolean) {
    setBusy(true);
    try {
      // The native side decides whether a call is running, not this possibly outdated line.
      const closed = await invoke<boolean>('mcp_service_close', { projectId, label: row.label, chatArea: row.area, force });
      setAsking(closed ? undefined : row.area);
    } catch { /* The reload shows what is still there. */ }
    await reload();
    setBusy(false);
  }
  if (!rows.length) return null;
  return <ul className="mcp-instances">{rows.map(row => {
    const area = t(areas[row.area]);
    const minutes = Math.floor((row.idle ?? 0) / 60);
    const state = row.phase !== 'idle' ? t(phases[row.phase]) : minutes ? t('空闲 {count} 分钟', { count: minutes }) : t('空闲不到 1 分钟');
    const memory = row.memory === null ? t('内存未知') : `${Math.round(row.memory / 1048576)} MB`;
    return <li key={row.area}>
      <span className="mcp-dot" data-phase={row.phase} aria-hidden="true" />
      <span className="mcp-state">{[area, state, ...(row.local && row.phase !== 'waiting' && row.phase !== 'starting' ? [memory] : [])].join(' · ')}</span>
      {confirming === row.area ? <div className="mcp-question" role="alertdialog" aria-label={t('关闭 {name}', { name: `${row.label} · ${area}` })}>
        <strong>{t('正在执行。现在关闭，这次调用可能已经生效，但无法确认结果。')}</strong>
        <div className="settings-actions"><button autoFocus disabled={busy} onClick={() => setAsking(undefined)}>{t('取消')}</button>
          <button className="catalog-danger" disabled={busy} onClick={() => void close(row, true)}>{t('仍要关闭')}</button></div></div> :
        <button className="mcp-close" disabled={busy} aria-label={t('关闭 {name}', { name: `${row.label} · ${area}` })}
          onClick={() => row.phase === 'busy' ? setAsking(row.area) : void close(row, false)}>{t('关闭')}</button>}
    </li>;
  })}</ul>;
}

function ServiceDetail({ projectId, list, row, guard, reload, edit, removed }: {
  projectId: string; list: Services; row: Service; guard: Guard; reload: () => Promise<Services | undefined>; edit: (original: Original) => void; removed: () => void;
}) {
  const t = useText();
  const [detail, setDetail] = useState<Detail | null>();
  const [problem, setProblem] = useState<Failure>();
  const [notice, setNotice] = useState<Label>();
  const [deleting, setDeleting] = useState(false);
  const [busy, setBusy] = useState(false);
  const [step, setStep] = useState<Step>();
  const [leaving, setLeaving] = useState<() => void>();
  const [targets, setTargets] = useState<{ value: string; label: string }[]>();
  const [target, setTarget] = useState('');
  const [copied, setCopied] = useState('');
  const test = useRef<ReturnType<typeof runTest> | null>(null);
  const base = { projectId, label: row.label };
  useEffect(() => {
    let live = true;
    invoke<Detail | null>('mcp_service_detail', { projectId, label: row.label }).then(value => { if (live) setDetail(value); })
      .catch(reason => { if (live) setProblem(failure(reason)); });
    return () => { live = false; };
  }, [projectId, row.label, list.revision]);
  useEffect(() => () => { test.current?.cancel(); test.current = null; }, []);
  useLayoutEffect(() => {
    guard(step ? proceed => { setLeaving(() => proceed); return false; } : null);
    return () => guard(null);
  }, [step, guard]);

  async function act(work: () => Promise<unknown>, done?: Label) {
    if (busy || step) return;
    setBusy(true); setProblem(undefined); setNotice(undefined);
    try { await work(); setNotice(done); } catch (reason) { setProblem(failure(reason)); void reload(); }
    finally { setBusy(false); }
  }
  async function retest() {
    if (busy || step) return;
    setProblem(undefined); setNotice(undefined); setStep('check');
    const run = runTest('mcp_service_retest', { ...base, revision: list.revision }, setStep);
    test.current = run;
    let reason: Failure | undefined;
    try { await run.done; } catch (error) { reason = failure(error); }
    if (test.current !== run) return;
    test.current = null;
    await reload();
    // A failed test is already part of the reloaded row, so it is not shown twice.
    setProblem(reason?.code === 'cancelled' || reason?.code === 'conflict' || reason?.code === 'busy' ? reason : undefined);
    setStep(undefined); setLeaving(undefined);
  }
  /** Only open workspaces can test a tool, and testing is part of adding it. */
  async function chooseTarget() {
    setCopied('');
    const saved = await invoke<{ projects: { projectId: string; displayName: string; state: string }[] }>('list_projects');
    const open = saved.projects.filter(p => p.state === 'open' && p.projectId !== projectId).map(p => ({ value: p.projectId, label: p.displayName }));
    setTargets(open); setTarget(open[0]?.value ?? '');
  }
  async function copy() {
    if (busy || step) return;
    setProblem(undefined); setNotice(undefined); setStep('check');
    const name = targets?.find(row => row.value === target)?.label ?? '';
    const run = runTest('mcp_service_copy', { ...base, targetId: target }, setStep);
    test.current = run;
    let reason: Failure | undefined;
    try { await run.done; } catch (error) { reason = failure(error); }
    if (test.current !== run) return;
    test.current = null;
    if (reason) setProblem(reason); else { setTargets(undefined); setCopied(name); }
    setStep(undefined); setLeaving(undefined);
  }
  const off = busy || !!step;
  return <div className="mcp-detail" aria-busy={off}>
    <p>{[row.preset && Object.hasOwn(templates, row.preset) && templates[preset(row.preset) as 'ssh'].title, row.kind === 'http' ? 'HTTP' : row.kind, detail?.server,
      detail && t('协议 {version}', { version: detail.protocol }), row.readAt && t('更新于 {time}', { time: new Date(row.readAt).toLocaleString() })].filter(Boolean).join(' · ')}</p>
    {deleting ? <div className="mcp-question" role="alertdialog" aria-label={t('确认删除')}><strong>{t('确认删除 {name}？配置、工具列表和日志会一并删除。', { name: row.label })}</strong>
      <div className="settings-actions"><button autoFocus disabled={off} onClick={() => setDeleting(false)}>{t('取消')}</button>
        <button className="catalog-danger" disabled={off} onClick={() => void act(async () => {
          await invoke('mcp_service_remove', { ...base, revision: list.revision }); await reload(); removed();
        })}>{t('删除')}</button></div></div> :
      leaving && step ? <div className="mcp-question" role="alertdialog" aria-label={t('测试还在进行，离开会取消测试。')}><strong>{t('测试还在进行，离开会取消测试。')}</strong>
        <div className="settings-actions"><button autoFocus onClick={() => setLeaving(undefined)}>{t('继续等待')}</button><button className="catalog-danger" onClick={leaving}>{t('离开')}</button></div></div> :
      <div className="settings-actions mcp-actions">
        <button disabled={off} onClick={() => void act(async () => {
          const content = await invoke<string>('mcp_service_content', base);
          edit({ label: row.label, preset: preset(row.preset), content });
        })}>{t('编辑')}</button>
        {step ? <button onClick={() => test.current?.cancel()}>{t('取消测试')}</button> : <button disabled={off} onClick={() => void retest()}>{t('重新测试')}</button>}
        <button disabled={off} onClick={() => void act(() => invoke('mcp_service_clear_logs', base), '已清除日志。')}>{t('清除日志')}</button>
        <button disabled={off} aria-expanded={!!targets} onClick={() => targets ? setTargets(undefined) : void act(chooseTarget)}>{t('复制到其他工作区')}</button>
        <button disabled={off} className="catalog-danger" onClick={() => setDeleting(true)}>{t('删除')}</button>
      </div>}
    {targets && (targets.length ? <div className="mcp-question"><Dropdown label={t('目标工作区')} value={target} options={targets} disabled={off} onChange={setTarget} />
      <p>{t('会带上密码，并在目标工作区测试一次，成功后才保存。')}</p>
      <div className="settings-actions"><button disabled={off} onClick={() => setTargets(undefined)}>{t('取消')}</button><button disabled={off} onClick={() => void copy()}>{t('复制并测试')}</button></div></div> :
      <p role="status">{t('没有其他已打开的工作区。')}</p>)}
    {copied && <output role="status">{t('已复制到 {name}。', { name: copied })}</output>}
    <div className="mcp-areas" role="group" aria-label={t('可以使用的区域')}><span>{t('可以使用的区域')}</span>{(Object.keys(areas) as Area[]).map(area => <label key={area}>
      <input type="checkbox" disabled={off} checked={!row.off.includes(area)} onChange={event => {
        const enabled = event.target.checked;
        void act(async () => { await invoke('mcp_service_place', { ...base, revision: list.revision, chatArea: area, enabled }); await reload(); });
      }} />{t(areas[area])}</label>)}</div>
    {(step || notice) && <output role="status">{t(step ? steps[step] : notice!)}</output>}
    {problem && <Trouble failure={problem} usage={list.usage} />}
    {!step && !problem && row.failure && <Trouble failure={row.failure} title="最近一次测试失败" />}
    {detail === null && <p role="alert">{t('工具列表已失效，请重新测试。')}</p>}
    {detail && <ul className="mcp-tools">{detail.tools.map(tool => <li key={tool.name}>
      <details><summary><span>{tool.name}</span>{tool.readOnly && <small>{t('声明只读')}</small>}{tool.problem && <small>{t('不可用')}</small>}</summary>
        {tool.description && <p>{tool.description}</p>}
        {tool.problem ? <p>{tool.problem}</p> : <><span className="mcp-note">{t('参数格式')}</span><pre>{JSON.stringify(tool.inputSchema, null, 2)}</pre></>}</details>
      <button className="mcp-common" aria-pressed={tool.common} disabled={off || !!tool.problem || !tool.enabled && !tool.common} title={t('工具过多时仍直接提供给模型')} aria-label={t('将 {name} 标为常用', { name: tool.name })}
        onClick={() => void act(async () => { await invoke('mcp_service_switch', { ...base, revision: list.revision, enabled: !tool.common, tool: tool.name, common: true }); await reload(); })}>{t('常用')}</button>
      <button className="settings-switch" role="switch" disabled={off || !!tool.problem} aria-checked={tool.enabled && !tool.problem} aria-label={t('启用 {name}', { name: tool.name })}
        onClick={() => void act(async () => { await invoke('mcp_service_switch', { ...base, revision: list.revision, enabled: !tool.enabled, tool: tool.name }); await reload(); })} />
    </li>)}</ul>}
  </div>;
}
