import { useLayoutEffect, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { useText } from '../i18n/context';
import type { Label } from '../i18n';
import { Icon } from '../shell/Icon';
import { areaName, type Target } from '../shell/projects';
import './mcp.css';

type Scope = Target & { sessionId: string };
type Selection = { name: string; javascript: boolean; install: null | { version: string; source: string; bytes: number } };
type Tool = { name: string; description: string; inputSchema: Record<string, unknown> };
type Approval = { id: string; name: string; arguments: Record<string, unknown> };
type Receipt = { kind: 'denied' } | { kind: 'result'; text: string };
const issues: Record<string, Label> = {
  invalid: '请检查所选程序或服务地址。', dependency: 'Node.js 不兼容或安装失败，请检查依赖。', vault: '无法访问系统凭据存储。',
  offline: '工具连接中断，未自动重试。', exited: '工具进程已退出，请重新连接。', notReadOnly: '未找到可用的只读工具。',
  protocol: '工具响应无效，请重新连接。', failed: '工具调用失败，未自动重试。', timeout: '工具连接中断，未自动重试。',
};

/** Release only this panel's handle. A late reply never attaches to a subsequent connection. */
function disconnect(scope: Scope) {
  void invoke('mcp_disconnect', { scope }).catch(() => { /* Exit also reaps the native registry. */ });
}

/** One transient connection per open panel. The component has no access to chat drafts or execution commands. */
export function McpPanel({ target, project }: { target: Target; project: string }) {
  const t = useText();
  const session = useRef<Scope | null>(null);
  const secret = useRef<HTMLInputElement>(null);
  const locked = useRef(false);
  const [step, setStep] = useState<'choose' | 'local' | 'http' | 'tools' | 'approve' | 'response'>('choose');
  const [busy, setBusy] = useState<Label>();
  const [error, setError] = useState<Label>();
  const [url, setUrl] = useState('');
  const [selection, setSelection] = useState<Selection>();
  const [tools, setTools] = useState<Tool[]>([]);
  const [index, setIndex] = useState(0);
  const [args, setArgs] = useState('{}');
  const [approval, setApproval] = useState<Approval>();
  const [answer, setAnswer] = useState<Receipt>();
  const tool = tools[index];
  const service = selection?.name ?? url;
  useLayoutEffect(() => () => {
    const scope = session.current;
    session.current = null;
    if (scope) disconnect(scope);
  }, []);

  /** Expire the handle before notifying Rust so late picker, install and call replies are harmless. */
  function reset() {
    const scope = session.current;
    session.current = null;
    locked.current = false;
    if (scope) disconnect(scope);
    if (secret.current) secret.current.value = '';
    setBusy(undefined); setError(undefined); setStep('choose'); setSelection(undefined); setUrl('');
    setTools([]); setIndex(0); setArgs('{}'); setApproval(undefined); setAnswer(undefined);
  }

  /** Serialize actions on the originating scope. Do not display raw native errors or retry a call. */
  async function request<T>(command: string, data: object, label: Label, accept: (result: T) => void) {
    if (locked.current) return;
    const scope = session.current ?? { ...target, sessionId: crypto.randomUUID() };
    session.current = scope;
    locked.current = true;
    setError(undefined); setBusy(label);
    try {
      const result = await invoke<T>(command, { scope, ...data });
      if (session.current === scope) accept(result);
      else disconnect(scope);
    } catch (reason) {
      if (session.current !== scope) return;
      if (command === 'mcp_prepare' && reason === 'invalid') setError('请核对工具参数和格式。');
      else {
        reset();
        setError(typeof reason === 'string' && Object.hasOwn(issues, reason) ? issues[reason] : '工具连接中断，未自动重试。');
      }
    } finally {
      if (session.current === scope) { locked.current = false; setBusy(undefined); }
    }
  }

  /** The OS picker inspects a native entry without starting a process or installing dependencies. */
  function select() {
    void request<Selection | null>('mcp_select', {}, '选择本机可执行文件或 JS 入口', entry => {
      if (!entry) { reset(); return; }
      setSelection(entry); setStep('local');
    });
  }

  /** Connect only after an explicit click. Bearer credentials never enter React state or browser storage. */
  function connect() {
    const connection = selection ? { kind: 'local', install: !!selection.install } : { kind: 'http', url, token: secret.current?.value ?? '' };
    if (secret.current) secret.current.value = '';
    void request<Tool[]>('mcp_connect', { connection }, selection?.install ? '正在安装 Node.js…' : '正在连接工具…', rows => {
      if (!Array.isArray(rows) || !rows.length) throw 'notReadOnly';
      setTools(rows); setStep('tools');
    });
  }

  /** A review creates an immutable native plan, never a tools/call request. */
  function prepare() {
    if (!tool) return;
    let parameters: unknown;
    try { parameters = JSON.parse(args); } catch { setError('请核对工具参数和格式。'); return; }
    if (!parameters || typeof parameters !== 'object' || Array.isArray(parameters)) { setError('请核对工具参数和格式。'); return; }
    void request<Approval>('mcp_prepare', { name: tool.name, arguments: parameters }, '核对调用', plan => {
      if (!plan?.id || plan.name !== tool.name) throw 'protocol';
      setApproval(plan); setStep('approve');
    });
  }

  /** Confirm or refuse the exact displayed plan. The UI cannot substitute another method or payload. */
  function decide(allow: boolean) {
    if (!approval) return;
    void request<Receipt>('mcp_decide', { id: approval.id, allow }, allow ? '正在调用工具…' : '拒绝', result => {
      if (allow ? result?.kind !== 'result' || typeof result.text !== 'string' : result?.kind !== 'denied') throw 'protocol';
      setApproval(undefined); setAnswer(result); setStep('response');
    });
  }

  return <section className="provider-form mcp-panel" aria-label={t('MCP 工具')}>
    <div className="mcp-scope"><Icon name="folder" size={14} /><span className="truncate" title={project}>{project}</span> / <strong>{t(areaName[target.chatArea])}</strong></div>
    {busy ? <output role="status">{t(busy)}</output> : <>
      {step === 'choose' && <>
        <p>{t('连接后可查看工具用途，调用前逐次确认。关闭面板即断开。')}</p>
        <button className="dialog-row" onClick={select}><Icon name="tools" /><span>{t('本地程序 · stdio')}<small>{t('选择本机可执行文件或 JS 入口')}</small></span><Icon name="chevron" size={14} /></button>
        <button className="dialog-row" onClick={() => { setError(undefined); setStep('http'); }}><Icon name="office" /><span>{t('远程服务 · HTTP')}<small>Streamable HTTP</small></span><Icon name="chevron" size={14} /></button>
      </>}
      {step === 'http' && <>
        <label>{t('服务地址')}<input type="url" value={url} autoComplete="off" spellCheck={false} placeholder="https://example.org/mcp" onChange={e => setUrl(e.target.value.trim())} /></label>
        <label>{t('访问令牌（可选）')}<input type="password" ref={secret} maxLength={2048} autoComplete="off" /></label>
        <small>{t('使用 HTTPS；本机回环可用 HTTP。令牌只用于本次连接。')}</small>
      </>}
      {step !== 'choose' && step !== 'http' && <div className="mcp-service" title={service}>{service}</div>}
      {step === 'local' && selection && <>
        <small>{t('仅启动可信程序。它将以你的系统权限运行，不会自动收到聊天或草稿。')}</small>
        {selection.install ? <><strong>Node.js {selection.install.version} · {(selection.install.bytes / 1e6).toFixed(1)} MB · {selection.install.source}</strong><small>{t('将安装专用 Node.js，不修改系统 PATH。')}</small></> : selection.javascript && <strong>{t('复用本机 Node.js')}</strong>}
      </>}
      {step === 'tools' && tool && <>
        <label>{t('只读')}<select value={index} onChange={e => { setIndex(Number(e.target.value)); setArgs('{}'); setError(undefined); }}>
          {tools.map((item, i) => <option value={i} key={item.name}>{item.name}</option>)}
        </select></label>
        <strong>{tool.name}</strong><small>{tool.description}</small>
        <details><summary>{t('参数格式')}</summary><pre>{JSON.stringify(tool.inputSchema, null, 2)}</pre></details>
        <label>{t('调用参数（JSON）')}<textarea value={args} rows={3} spellCheck={false} onChange={e => { setArgs(e.target.value); setError(undefined); }} /></label>
      </>}
      {step === 'approve' && approval && <>
        <strong>{approval.name} · {t('只读')}</strong><small>{tool?.description}</small>
        <pre>{JSON.stringify(approval.arguments, null, 2)}</pre>
        <small>{t('服务声明为只读。请确认服务可信，再授权本次调用。')}</small>
      </>}
      {step === 'response' && answer && <div role="status">{answer.kind === 'denied' ? t('已拒绝，未调用工具。') : <><strong>{t('工具返回')} · {tool?.name}</strong><pre>{answer.text}</pre></>}</div>}
      {error && <span role="alert">{t(error)}</span>}
    </>}
    {(busy || step !== 'choose') && <div className="settings-actions">
      <button onClick={reset}>{t(!busy && tools.length ? '断开连接' : '取消')}</button>
      {!busy && <>
        {(step === 'http' || step === 'local') && <button className="filled" disabled={!selection && !url} onClick={connect}>{t(selection?.install ? '安装并配置' : '连接并查看工具')}</button>}
        {step === 'tools' && <button className="filled" onClick={prepare}>{t('核对调用')}</button>}
        {step === 'approve' && <><button onClick={() => decide(false)}>{t('拒绝')}</button><button className="filled" onClick={() => decide(true)}>{t('允许一次')}</button></>}
        {step === 'response' && <button onClick={() => { setAnswer(undefined); setStep('tools'); }}>{t('返回列表')}</button>}
      </>}
    </div>}
  </section>;
}
